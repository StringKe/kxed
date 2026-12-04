use super::descriptor::{schema_of, ProcedureKind};
use super::placement::shape_mismatch;
use futures_util::stream::{BoxStream, Stream, StreamExt};
use kxed_core::AppErr;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::sync::mpsc;
use utoipa::ToSchema;

/// 生产端与消费端之间的元素数；满了生产端等待，这就是背压，流式 query 与 mutation 因此不丢元素。
pub const STREAM_BUFFER: usize = 16;

/// 流式 procedure 的返回值：返回类型是它就是流，没有第二种标记。没有最终值，需要汇总时汇总是最后一个元素。
/// 第一次被读时在独立 task 里推进，经容量 [`STREAM_BUFFER`] 的有界通道交付；消费端断开后在下一个元素边界丢弃。
pub struct Streamed<T> {
    state: State<T>,
}

enum State<T> {
    Idle {
        source: BoxStream<'static, Result<T, AppErr>>,
        cancel_on_close: bool,
    },
    Running(mpsc::Receiver<Result<T, AppErr>>),
    Finished,
}

impl<T> Streamed<T> {
    pub fn new(stream: impl Stream<Item = Result<T, AppErr>> + Send + 'static) -> Self {
        Self {
            state: State::Idle {
                source: stream.boxed(),
                cancel_on_close: false,
            },
        }
    }

    /// mutation 的两次 `yield` 之间是完整的写入单位，只在元素边界停；query 与 subscription 没有副作用，断开即停，订阅随之释放。
    fn for_kind(mut self, kind: ProcedureKind) -> Self {
        if let State::Idle {
            cancel_on_close, ..
        } = &mut self.state
        {
            *cancel_on_close = kind != ProcedureKind::Mutation;
        }
        self
    }
}

/// 订阅快照按流元素编码成 `Value`：与订阅事件走同一份 wire 形状。
#[doc(hidden)]
pub fn encode_snapshot<T: Serialize>(value: T) -> Result<Value, AppErr> {
    encode(&value)
}

impl<T: Send + 'static> Stream for Streamed<T> {
    type Item = Result<T, AppErr>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if let State::Idle { .. } = self.state {
            let State::Idle {
                source,
                cancel_on_close,
            } = std::mem::replace(&mut self.state, State::Finished)
            else {
                unreachable!("checked above");
            };
            let (sender, receiver) = mpsc::channel(STREAM_BUFFER);
            tokio::spawn(pump(source, sender, cancel_on_close));
            self.state = State::Running(receiver);
        }
        match &mut self.state {
            State::Running(receiver) => receiver.poll_recv(cx),
            _ => Poll::Ready(None),
        }
    }
}

async fn pump<T>(
    mut source: BoxStream<'static, Result<T, AppErr>>,
    sender: mpsc::Sender<Result<T, AppErr>>,
    cancel_on_close: bool,
) {
    loop {
        let item = if cancel_on_close {
            tokio::select! {
                biased;
                () = sender.closed() => return,
                item = source.next() => item,
            }
        } else {
            source.next().await
        };
        let Some(item) = item else { return };
        let failed = item.is_err();
        if sender.send(item).await.is_err() || failed {
            return;
        }
    }
}

impl<T> std::fmt::Debug for Streamed<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Streamed")
    }
}

/// 流元素：`value` 是元素本身，`seq` 是可靠订阅的发布序号，普通流为 0；`epoch` 是可靠订阅的主题代际标识。
#[derive(Clone, Debug, PartialEq)]
pub struct WireItem {
    pub value: Value,
    pub seq: u64,
    pub epoch: Option<String>,
}

/// 对外入口拿到的结果：一个值，或逐个元素的流。
pub enum WireOutput {
    Value(Value),
    Stream(BoxStream<'static, Result<WireItem, AppErr>>),
}

impl std::fmt::Debug for WireOutput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Value(value) => formatter.debug_tuple("Value").field(value).finish(),
            Self::Stream(_) => formatter.write_str("Stream"),
        }
    }
}

/// 流元素类型：`#[subscription(topic = ..)]` 没写 `emits` 时，事件名取它的 `ToSchema` 名。
pub trait StreamElement {
    type Item;
}

impl<T> StreamElement for Streamed<T> {
    type Item = T;
}

/// `#[subscription]` 必须在 wfcheck 阶段校验返回 `Streamed<T>`，避免 `const assert!` 在大量级联报错之后才报 E0080。
#[diagnostic::on_unimplemented(
    message = "`#[subscription]` must return `Result<Streamed<T>, AppErr>`, got `{Self}`",
    label = "return `Result<Streamed<T>, AppErr>` here",
    note = "subscriptions stream events to callers; wrap the item type in `kxed::Streamed<T>`"
)]
pub trait SubscriptionOutput {}

impl<T> SubscriptionOutput for Streamed<T> {}

/// 跨进程执行位置（`dispatch` / `task` / `resident`）不能返回 `Streamed<T>`，在 wfcheck 阶段给出单点诊断。
#[diagnostic::on_unimplemented(
    message = "a procedure that returns `{Self}` cannot use `dispatch`, `task` or `resident`",
    label = "drop the execution position, or return a non-streamed Serialize + Deserialize value",
    note = "a `Streamed<T>` stream stays in the receiving process and cannot cross process boundaries"
)]
pub trait PositionedOutput {}

#[diagnostic::do_not_recommend]
impl<T: Serialize + DeserializeOwned> PositionedOutput for T {}

/// 输出与流元素都要求双向 serde 与 `ToSchema`：放置为远程时结果要反序列化回来。
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be the output of a procedure",
    note = "derive Serialize, Deserialize and ToSchema on the output type, or return `Streamed<T>` with such a `T`"
)]
pub trait OutputShape: Send + 'static {
    const STREAM: bool;

    fn schema() -> Value;

    fn into_wire(self, kind: ProcedureKind) -> Result<WireOutput, AppErr>;

    /// 放置为远程时把转发回来的结果还原成本类型。
    fn from_wire(wire: WireOutput) -> Result<Self, AppErr>
    where
        Self: Sized;
}

impl<T> OutputShape for T
where
    T: Serialize + DeserializeOwned + ToSchema + Send + 'static,
{
    const STREAM: bool = false;

    fn schema() -> Value {
        schema_of::<T>()
    }

    fn into_wire(self, _kind: ProcedureKind) -> Result<WireOutput, AppErr> {
        encode(&self).map(WireOutput::Value)
    }

    fn from_wire(wire: WireOutput) -> Result<Self, AppErr> {
        match wire {
            WireOutput::Value(value) => decode(value),
            WireOutput::Stream(_) => Err(shape_mismatch("a stream came back for a single value")),
        }
    }
}

impl<T> OutputShape for Streamed<T>
where
    T: Serialize + DeserializeOwned + ToSchema + Send + 'static,
{
    const STREAM: bool = true;

    fn schema() -> Value {
        schema_of::<T>()
    }

    fn into_wire(self, kind: ProcedureKind) -> Result<WireOutput, AppErr> {
        Ok(WireOutput::Stream(
            self.for_kind(kind)
                .map(|item| {
                    item.and_then(|value| {
                        encode(&value).map(|value| WireItem {
                            value,
                            seq: 0,
                            epoch: None,
                        })
                    })
                })
                .boxed(),
        ))
    }

    fn from_wire(wire: WireOutput) -> Result<Self, AppErr> {
        match wire {
            WireOutput::Stream(stream) => Ok(Self::new(
                stream.map(|item| item.and_then(|item| decode(item.value))),
            )),
            WireOutput::Value(_) => Err(shape_mismatch("a single value came back for a stream")),
        }
    }
}

fn encode(value: &impl Serialize) -> Result<Value, AppErr> {
    serde_json::to_value(value).map_err(AppErr::internal)
}

fn decode<T: DeserializeOwned>(value: Value) -> Result<T, AppErr> {
    serde_json::from_value(value).map_err(shape_mismatch)
}

/// 函数返回类型只接受 `Result<O, AppErr>`；按 trait 判定，类型别名照常可用。
#[diagnostic::on_unimplemented(
    message = "a procedure returns `Result<O, AppErr>`, not `{Self}`",
    label = "change the return type to `Result<O, AppErr>`"
)]
pub trait ProcedureReturn {
    type Ok: OutputShape;
}

impl<O: OutputShape> ProcedureReturn for Result<O, AppErr> {
    type Ok = O;
}
