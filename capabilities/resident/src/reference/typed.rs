//! 按消息类型的公开调用面：消息经 [`ResidentMessage`] 装进 wire 枚举，应答取回该消息自己的 reply 类型。
//! `M: ResidentMessage<R>` 只放在方法上，future 只按 reply 类型泛型：漏写 `#[handles]` 时报错落在调用处，
//! 不会出现在 `.await` 上，rustc 因此不再建议删掉 `.await`。

use super::ResidentRef;
use crate::error::ResidentCallError;
use crate::{Resident, ResidentMessage};
use std::future::Future;
use std::pin::Pin;
use std::task::{ready, Context, Poll};
use std::time::Duration;

type Pending<'a, T, E> = Pin<Box<dyn Future<Output = Result<T, ResidentCallError<E>>> + Send + 'a>>;

impl<R: Resident> ResidentRef<R> {
    /// 用 `residents.call_timeout` 作为默认截止时间；返回值 `.await` 后才发出调用。
    /// # Errors
    /// `handle` 与 `activate` 的业务错误分别是 `Business`、`Activate`，其余变体是框架失败，各自能否重试见 [`ResidentCallError`]。
    pub fn call<M: ResidentMessage<R>>(&self, message: M) -> ResidentCallFuture<'_, R, M::Reply> {
        self.typed_call(message, None)
    }

    /// 显式指定等待时长的 [`Self::call`]：`deadline` 是从现在起的相对时长，不是绝对时刻；错误分类相同。
    pub fn call_until<M: ResidentMessage<R>>(
        &self,
        message: M,
        deadline: Duration,
    ) -> ResidentCallFuture<'_, R, M::Reply> {
        self.typed_call(message, Some(deadline))
    }

    fn typed_call<M: ResidentMessage<R>>(
        &self,
        message: M,
        deadline: Option<Duration>,
    ) -> ResidentCallFuture<'_, R, M::Reply> {
        ResidentCallFuture {
            reference: self,
            call: Some(message.into_call()),
            deadline,
            decode: M::from_reply,
            pending: None,
        }
    }

    /// 单向 at-most-once 投递：本机 owner 时 `Ok` 表示已进 mailbox；远端时 `Ok` 只表示 owner 进程的传输层已收下，接收方已不是 owner 时转发恰好一跳，再不命中则丢弃并计入 `kxed_resident_notify_drop_total`。
    /// 与 `call` 共用 `residents.call_retry` 预算，只重试确定没投递出去的 `Unavailable` 与 `Busy`，冷 key 的接管握手因此能在同一次 notify 里完成。
    /// 不参与 `kxed_resident_call_total` 与 `kxed_resident_call_retry_total`。
    pub fn notify<M: ResidentMessage<R>>(&self, message: M) -> ResidentNotifyFuture<'_, R> {
        ResidentNotifyFuture {
            reference: self,
            call: Some(message.into_call()),
            pending: None,
        }
    }
}

/// [`ResidentRef::call`] 与 [`ResidentRef::call_until`] 返回的 future，输出该消息的 reply `T`。
#[must_use = "a Resident call is sent only when the future is awaited"]
pub struct ResidentCallFuture<'a, R: Resident, T> {
    reference: &'a ResidentRef<R>,
    call: Option<Result<R::Call, ResidentCallError<R::Error>>>,
    deadline: Option<Duration>,
    decode: fn(R::Reply) -> Option<T>,
    pending: Option<Pending<'a, R::Reply, R::Error>>,
}

/// [`ResidentRef::notify`] 返回的 future。
#[must_use = "a Resident notify is sent only when the future is awaited"]
pub struct ResidentNotifyFuture<'a, R: Resident> {
    reference: &'a ResidentRef<R>,
    call: Option<Result<R::Call, ResidentCallError<R::Error>>>,
    pending: Option<Pending<'a, (), R::Error>>,
}

// 没有字段被结构性 pin：编码好的调用在首次 poll 时按值取出，进行中的调用已经装在 `Pin<Box<_>>` 里。
impl<R: Resident, T> Unpin for ResidentCallFuture<'_, R, T> {}
impl<R: Resident> Unpin for ResidentNotifyFuture<'_, R> {}

impl<'a, R: Resident, T> Future for ResidentCallFuture<'a, R, T> {
    type Output = Result<T, ResidentCallError<R::Error>>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if let Some(call) = this.call.take() {
            let call = match call {
                Ok(call) => call,
                Err(error) => return Poll::Ready(Err(error)),
            };
            let reference: &'a ResidentRef<R> = this.reference;
            let pending: Pending<'a, R::Reply, R::Error> =
                Box::pin(reference.call_until_raw(call, this.deadline));
            this.pending = Some(pending);
        }
        let pending = this
            .pending
            .as_mut()
            .expect("ResidentCallFuture polled after completion");
        let reply = ready!(pending.as_mut().poll(cx));
        this.pending = None;
        let decode = this.decode;
        Poll::Ready(reply.and_then(|reply| decode(reply).ok_or(ResidentCallError::Codec)))
    }
}

impl<'a, R: Resident> Future for ResidentNotifyFuture<'a, R> {
    type Output = Result<(), ResidentCallError<R::Error>>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if let Some(call) = this.call.take() {
            let call = match call {
                Ok(call) => call,
                Err(error) => return Poll::Ready(Err(error)),
            };
            let reference: &'a ResidentRef<R> = this.reference;
            let pending: Pending<'a, (), R::Error> = Box::pin(reference.notify_raw(call));
            this.pending = Some(pending);
        }
        let pending = this
            .pending
            .as_mut()
            .expect("ResidentNotifyFuture polled after completion");
        let outcome = ready!(pending.as_mut().poll(cx));
        this.pending = None;
        Poll::Ready(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ResidentCtx, ResidentId, ResidentService, ResidentSettings};
    use bytes::Bytes;
    use kxed_core::plugin::AppState;
    use kxed_fabric::{tcp_pair, AskHandlerError, Envelope, FabricHandle, MailboxHandler};
    use serde::{Deserialize, Serialize};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[derive(Debug, Serialize, Deserialize)]
    struct Probe;

    /// 编码必然失败的消息：证明 `Codec` 在任何出站之前返回。
    struct Unencodable;

    struct Room;

    impl Resident for Room {
        type Call = Probe;
        type Reply = u64;
        type Error = String;
        const NAME: &'static str = "kxed.resident.tests.typed-room";
        const KEY: u64 = 40_601;
        const MAX_ENCODED_CALL_BYTES: usize = 64;
        const MAX_ENCODED_REPLY_BYTES: usize = 64;
        const IDLE_TIMEOUT: Duration = Duration::ZERO;

        async fn activate(_ctx: &ResidentCtx) -> Result<Self, String> {
            Ok(Room)
        }

        async fn handle(&mut self, _call: Probe, _ctx: &ResidentCtx) -> Result<u64, String> {
            Ok(1)
        }
    }

    impl ResidentMessage<Room> for Unencodable {
        type Reply = u64;

        fn into_call(self) -> Result<Probe, ResidentCallError<String>> {
            Err(ResidentCallError::Codec)
        }

        fn from_reply(reply: u64) -> Option<u64> {
            Some(reply)
        }
    }

    type AskFuture = Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>>;

    /// owner 侧只计数、从不回复：远端调用必然以 `Timeout` 结束。
    struct SilentOwner {
        received: Arc<AtomicUsize>,
    }

    impl MailboxHandler for SilentOwner {
        fn on_tell(&self, _envelope: Envelope) {
            self.received.fetch_add(1, Ordering::Relaxed);
        }

        fn on_ask(&self, _envelope: Envelope) -> AskFuture {
            self.received.fetch_add(1, Ordering::Relaxed);
            Box::pin(std::future::pending())
        }
    }

    async fn room(received: Arc<AtomicUsize>) -> (ResidentRef<Room>, FabricHandle) {
        let caller = Arc::new(SilentOwner {
            received: Arc::new(AtomicUsize::new(0)),
        });
        let (local, owner) = tcp_pair(caller, Arc::new(SilentOwner { received }))
            .await
            .expect("tcp_pair");
        let settings = ResidentSettings {
            call_timeout: Duration::from_millis(120),
            ..ResidentSettings::default()
        };
        let service = Arc::new(ResidentService::with_fixed_foreign(
            settings,
            AppState::default(),
            local,
            owner.local_id(),
        ));
        (
            service.resident::<Room>(ResidentId::new("typed-1").unwrap()),
            owner,
        )
    }

    fn require_send<T: Send>(value: T) -> T {
        value
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_call_is_sent_only_when_awaited() {
        let received = Arc::new(AtomicUsize::new(0));
        let (room, _owner) = room(received.clone()).await;
        let pending = require_send(room.call(Probe));
        tokio::task::yield_now().await;
        assert_eq!(received.load(Ordering::Relaxed), 0);
        assert_eq!(pending.await, Err(ResidentCallError::Timeout));
        assert_eq!(received.load(Ordering::Relaxed), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_unencodable_message_fails_with_codec_before_sending() {
        let received = Arc::new(AtomicUsize::new(0));
        let (room, _owner) = room(received.clone()).await;
        assert_eq!(room.call(Unencodable).await, Err(ResidentCallError::Codec));
        assert_eq!(
            room.notify(Unencodable).await,
            Err(ResidentCallError::Codec)
        );
        assert_eq!(received.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn an_invalid_id_or_a_missing_service_fails_at_call_time() {
        use crate::AppCtxResidents;
        use kxed_core::AppCtx;
        let ctx = AppCtx::new(AppState::default());
        let invalid = ctx.resident::<Room>("");
        assert!(invalid.id().is_none());
        assert!(matches!(
            invalid.call(Probe).await,
            Err(ResidentCallError::InvalidId(_))
        ));
        assert!(matches!(
            invalid.notify(Probe).await,
            Err(ResidentCallError::InvalidId(_))
        ));
        let missing = ctx.resident::<Room>("room-1");
        assert_eq!(missing.call(Probe).await, Err(ResidentCallError::Closed));
        assert_eq!(missing.stop().await, Err(ResidentCallError::Closed));
        assert_eq!(
            missing.is_owned_locally(),
            Err(crate::ResidentError::Closed)
        );
    }
}
