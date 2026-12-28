//! 组件声明的流：`LiveComponent::streams` 给出本页应有的订阅与流式 query，`EventCtx::start_stream` 启动只属于本次事件的流式 mutation。
//! 元素按流进本页收件箱，由 `on_stream` 在页锁内消费，合同见 `plugins/livecell/engine/docs/LIVECELL.md`。

use super::carried::Carried;
use super::{EventCtx, LiveResult};
use crate::runtime::TopicMessage;
use futures_util::Stream;
use serde_json::Value;
use std::pin::Pin;

/// 流的元素序列；`Err` 之后不再读取。
pub type LiveStream = Pin<Box<dyn Stream<Item = LiveResult<Value>> + Send>>;

/// 一条流的声明：key 在本页内唯一，每个元素都带着它。
pub struct StreamSpec {
    pub(crate) key: String,
    pub(crate) source: StreamSource,
    pub(crate) carried: Carried,
}

pub(crate) enum StreamSource {
    Procedure {
        name: &'static str,
        input: Value,
    },
    /// `Mutex` 只为让 `EventCtx` 保持 `Sync`，流从不被共享读取。
    Custom(std::sync::Mutex<LiveStream>),
}

impl StreamSpec {
    /// 以本页 viewer 调用流式 procedure；宿主经 `ProcedureRunner::stream` 走完整流水线。
    pub fn procedure(key: impl Into<String>, name: impl Into<&'static str>, input: Value) -> Self {
        Self {
            key: key.into(),
            source: StreamSource::Procedure {
                name: name.into(),
                input,
            },
            carried: Carried::capture(),
        }
    }

    /// 不经 procedure 的流，例如组件自己的计时器；授权由组件负责。
    pub fn new(
        key: impl Into<String>,
        stream: impl Stream<Item = LiveResult<Value>> + Send + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            source: StreamSource::Custom(std::sync::Mutex::new(Box::pin(stream))),
            carried: Carried::capture(),
        }
    }

    pub fn key(&self) -> &str {
        &self.key
    }
}

/// `on_stream` 收到的一项：某条流的元素，`key` 是声明时的 key。
#[derive(Clone, Debug, PartialEq)]
pub struct StreamItem {
    key: String,
    value: Value,
}

impl StreamItem {
    pub(crate) fn new(key: String, value: Value) -> Self {
        Self { key, value }
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn value(&self) -> &Value {
        &self.value
    }

    pub fn into_parts(self) -> (String, Value) {
        (self.key, self.value)
    }
}

impl EventCtx<'_> {
    /// 只属于本次事件的流，典型是流式 mutation：不进对账表，事件返回后启动，页面重挂后不重启。
    pub fn start_stream(&mut self, spec: StreamSpec) {
        self.streams.push(spec);
    }

    /// 登记一条出站 topic 消息：本条事件成功返回并释放当前页面锁后，由 runtime 统一走 `LivecellRuntime::publish` 派发（覆盖本机订阅页与跨节点 relay）；事件失败时不派发。
    pub fn publish(&mut self, topic: impl Into<String>, name: impl Into<String>, payload: Value) {
        self.publishes.push(TopicMessage::new(topic, name, payload));
    }

    pub(crate) fn take_publishes(&mut self) -> Vec<TopicMessage> {
        std::mem::take(&mut self.publishes)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn will_render_page(&self) -> bool {
        self.render_page
    }
}
