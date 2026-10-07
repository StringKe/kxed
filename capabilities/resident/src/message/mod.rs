//! 按消息类型的调用面：每种消息一个 `#[kxed::handles] impl Handles<M>`，调用方 `call(message)` 直接拿到该消息的 reply 类型。
//! wire 上是 `(message_key, postcard(M))`，owner 按 `(Resident 类型, message_key)` 找到登记的处理函数。

mod registry;

use crate::{Resident, ResidentCtx};
use bytes::Bytes;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::future::Future;

pub use registry::{
    accepts_message, decodes, dispatch_message, erased_handle, resident_wire_shape,
    validate_handlers, MessageHandlerReg,
};

/// Resident 处理一种消息 `M`。实现块必须标 `#[kxed::handles]`：它登记消息键、做自描述类型检查并实现 `HandlesRegistered`。
/// 同一实体的全部 `handle` 调用严格串行执行，`&mut self` 的独占性与单一入口时相同。
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not handle `{M}`",
    label = "no `Handles<{M}>` implementation for this Resident",
    note = "add `#[kxed::handles] impl Handles<{M}> for {Self} {{ type Reply = ..; async fn handle(..) }}`"
)]
pub trait Handles<M>: Resident + HandlesRegistered<M> {
    type Reply: Serialize + DeserializeOwned + Send + 'static;

    fn handle(
        &mut self,
        message: M,
        ctx: &ResidentCtx,
    ) -> impl Future<Output = Result<<Self as Handles<M>>::Reply, Self::Error>> + Send;
}

/// 只由 `#[kxed::handles]` 实现；缺少它说明实现块没有标注属性，消息不会被登记。
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`impl Handles<{M}> for {Self}` is missing `#[kxed::handles]`",
    label = "add `#[kxed::handles]` to this impl block",
    note = "`#[kxed::handles]` registers the message key and handler; without it `{Self}` cannot receive `{M}`"
)]
pub trait HandlesRegistered<M> {}

/// `#[resident]` 生成的 `Resident::Call`：消息键加 postcard 编码的消息体。
#[doc(hidden)]
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResidentCall {
    pub key: u64,
    pub body: Bytes,
}

/// `#[resident]` 生成的 `Resident::Reply`。`None` 表示 reply 无法编码：序列化它失败，
/// owner 侧因此按应答编码失败（`ReplyUndeliverable`）处置，与其他编码失败同一出口。
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct ResidentReply(pub Option<Bytes>);

impl Serialize for ResidentReply {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match &self.0 {
            Some(body) => body.serialize(serializer),
            None => Err(serde::ser::Error::custom("resident reply failed to encode")),
        }
    }
}

impl<'de> Deserialize<'de> for ResidentReply {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Bytes::deserialize(deserializer).map(|body| Self(Some(body)))
    }
}

/// 调用方把消息装进 `Resident::Call`、从 `Resident::Reply` 取回该消息的 reply。
/// `#[kxed::handles]` 为每种消息生成；`None` 表示编码或解码失败，调用方得到 `ResidentCallError::Codec`。
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{R}` does not handle `{Self}`",
    label = "no `Handles<{Self}>` implementation for this Resident",
    note = "add `#[kxed::handles] impl Handles<{Self}> for {R} {{ type Reply = ..; async fn handle(..) }}`"
)]
pub trait ResidentMessage<R: Resident>: Send + 'static {
    type Reply;

    fn into_call(self) -> Option<R::Call>;

    fn from_reply(reply: R::Reply) -> Option<Self::Reply>;
}

/// 手写 `Resident` 实现（不经 `#[resident]`）的 `Call` 本身就是一种消息，reply 即 `Resident::Reply`。
/// 等式约束放在 where 子句并标 `do_not_recommend`：未处理的消息才报成上面的 E0277，而不是暴露 `Resident::Call` 的 E0271。
#[diagnostic::do_not_recommend]
impl<R, C> ResidentMessage<R> for C
where
    R: Resident<Call = C>,
    C: Send + 'static,
{
    type Reply = R::Reply;

    fn into_call(self) -> Option<R::Call> {
        Some(self)
    }

    fn from_reply(reply: R::Reply) -> Option<R::Reply> {
        Some(reply)
    }
}

/// `#[kxed::handles]` 生成的 `ResidentMessage::into_call` 实现体。
#[doc(hidden)]
pub fn encode_message<M: Serialize>(key: u64, message: &M) -> Option<ResidentCall> {
    let body = postcard::to_allocvec(message).ok()?;
    Some(ResidentCall {
        key,
        body: Bytes::from(body),
    })
}

/// `#[kxed::handles]` 生成的 `ResidentMessage::from_reply` 实现体。
#[doc(hidden)]
pub fn decode_reply<T: DeserializeOwned>(reply: ResidentReply) -> Option<T> {
    postcard::from_bytes(reply.0.as_deref()?).ok()
}
