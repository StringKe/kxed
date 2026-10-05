//! 按消息类型的公开调用面：消息经 [`ResidentMessage`] 装进 wire 枚举，应答取回该消息自己的 reply 类型。

use super::ResidentRef;
use crate::error::ResidentCallError;
use crate::{Resident, ResidentMessage};
use std::time::Duration;

impl<R: Resident> ResidentRef<R> {
    /// 用 `residents.call_timeout` 作为默认截止时间。
    /// # Errors
    /// `handle` 与 `activate` 的业务错误分别是 `Business`、`Activate`，其余变体是框架失败，各自能否重试见 [`ResidentCallError`]。
    pub async fn call<M: ResidentMessage<R>>(
        &self,
        message: M,
    ) -> Result<M::Reply, ResidentCallError<R::Error>> {
        self.call_until(message, self.service.settings().call_timeout)
            .await
    }

    /// 显式指定截止时间的 [`Self::call`]，错误分类相同。
    pub async fn call_until<M: ResidentMessage<R>>(
        &self,
        message: M,
        deadline: Duration,
    ) -> Result<M::Reply, ResidentCallError<R::Error>> {
        let call = message.into_call().ok_or(ResidentCallError::Codec)?;
        let reply = self.call_until_raw(call, deadline).await?;
        M::from_reply(reply).ok_or(ResidentCallError::Codec)
    }

    /// 单向 at-most-once 投递：本机 owner 时 `Ok` 表示已进 mailbox；远端时 `Ok` 只表示 owner 进程的传输层已收下，接收方已不是 owner 时转发恰好一跳，再不命中则丢弃并计入 `kxed_resident_notify_dropped_total`。
    /// 与 `call` 共用 `residents.call_retry` 预算，只重试确定没投递出去的 `Unavailable` 与 `Busy`，冷 key 的接管握手因此能在同一次 notify 里完成。
    /// 不参与 `kxed_resident_call_total` 与 `kxed_resident_call_retried_total`。
    pub async fn notify<M: ResidentMessage<R>>(
        &self,
        message: M,
    ) -> Result<(), ResidentCallError<R::Error>> {
        self.notify_raw(message.into_call().ok_or(ResidentCallError::Codec)?)
            .await
    }
}
