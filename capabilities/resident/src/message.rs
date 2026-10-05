//! 按消息类型的调用面：每种消息一个 `Handles<M>` 实现，调用方 `call(message)` 直接拿到该消息的 reply 类型。

use crate::{Resident, ResidentCtx};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::future::Future;

/// Resident 处理一种消息 `M`；`#[resident(messages = [M => Reply, ..])]` 把声明的消息分派到对应实现。
/// 同一实体的全部 `handle` 调用严格串行执行，`&mut self` 的独占性与单一入口时相同。
pub trait Handles<M>: Resident {
    type Reply: Serialize + DeserializeOwned + Send + 'static;

    fn handle(
        &mut self,
        message: M,
        ctx: &ResidentCtx,
    ) -> impl Future<Output = Result<<Self as Handles<M>>::Reply, Self::Error>> + Send;
}

/// `#[resident]` 为每种消息生成：消息装进 wire 枚举，从 reply 枚举取回该消息自己的 reply。
/// `from_reply` 返回 `None` 只可能来自两端部署了不同的消息清单，调用方得到 `ResidentCallError::Codec`。
#[doc(hidden)]
pub trait ResidentMessage<R: Resident>: Send + 'static {
    type Reply;

    fn into_call(self) -> R::Call;

    fn from_reply(reply: R::Reply) -> Option<Self::Reply>;
}

/// 手写 `Resident` 实现（不经 `#[resident]`）的 `Call` 本身就是一种消息，reply 即 `Resident::Reply`。
impl<R: Resident> ResidentMessage<R> for <R as Resident>::Call {
    type Reply = R::Reply;

    fn into_call(self) -> R::Call {
        self
    }

    fn from_reply(reply: R::Reply) -> Option<R::Reply> {
        Some(reply)
    }
}
