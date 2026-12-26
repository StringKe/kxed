//! 按消息类型强类型分派的调用与单向通知入口。
//! `M: ResidentMessage<R>` 约束置于方法签名而非返回的 Future 类型上，使漏写 `#[handles]` 的编译诊断精确定位在调用处而避免干扰 `.await`。

use super::ResidentRef;
use crate::resident::error::ResidentCallError;
use crate::resident::{Resident, ResidentMessage};
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::Duration;

type Pending<'a, T, E> = Pin<Box<dyn Future<Output = Result<T, ResidentCallError<E>>> + Send + 'a>>;

impl<R: Resident> ResidentRef<R> {
    /// 以 `residents.call_timeout` 为时限向目标实体发起请求-应答调用；返回的 Future 在 `.await` 时实际发出请求。
    /// # Errors
    /// `handle` 与 `activate` 返回的业务错误分别映射为 [`ResidentCallError::Business`] 与 [`ResidentCallError::Activate`]，其余变体表示运行期或传输层失败。
    pub fn call<M: ResidentMessage<R>>(&self, message: M) -> ResidentCallFuture<'_, R, M::Reply> {
        self.typed_call(message, None)
    }

    /// 以显式给定的超时时长 `deadline` 发起请求-应答调用；其余语义与 [`Self::call`] 相同。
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

    /// 发起至多一次（at-most-once）的单向消息投递：本地归属时入队即返回 `Ok(())`，远端归属时在对端传输层确认接收后返回 `Ok(())`（对端失去归属时至多转发一跳，仍未命中则丢弃并计入 `kxed_resident_notify_drop_total`）。
    /// 与 `call` 共享 `residents.call_retry` 重试预算，仅对确定未投递的 `Unavailable` 与 `Busy` 执行退避重试。
    pub fn notify<M: ResidentMessage<R>>(&self, message: M) -> ResidentNotifyFuture<'_, R> {
        ResidentNotifyFuture {
            reference: self,
            call: Some(message.into_call()),
            pending: None,
        }
    }
}

/// [`ResidentRef::call`] 与 [`ResidentRef::call_until`] 返回的请求-应答 Future，解析为对应消息的应答类型 `T`。
#[must_use = "a Resident call is sent only when the future is awaited"]
pub struct ResidentCallFuture<'a, R: Resident, T> {
    reference: &'a ResidentRef<R>,
    call: Option<Result<R::Call, ResidentCallError<R::Error>>>,
    deadline: Option<Duration>,
    decode: fn(R::Reply) -> Option<T>,
    pending: Option<Pending<'a, R::Reply, R::Error>>,
}

/// [`ResidentRef::notify`] 返回的单向通知投递 Future。
#[must_use = "a Resident notify is sent only when the future is awaited"]
pub struct ResidentNotifyFuture<'a, R: Resident> {
    reference: &'a ResidentRef<R>,
    call: Option<Result<R::Call, ResidentCallError<R::Error>>>,
    pending: Option<Pending<'a, (), R::Error>>,
}

impl<R: Resident, T> Unpin for ResidentCallFuture<'_, R, T> {}
impl<R: Resident> Unpin for ResidentNotifyFuture<'_, R> {}

impl<'a, R: Resident, T> Future for ResidentCallFuture<'a, R, T> {
    type Output = Result<T, ResidentCallError<R::Error>>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if let Some(call) = this.call.take() {
            let call = match call {
                Ok(call) => call,
                Err(error) => {
                    let result = Err(error);
                    this.reference.record_call_outcome(&result);
                    return Poll::Ready(result);
                }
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
        let result =
            reply.and_then(|reply| decode(reply).ok_or(ResidentCallError::ReplyUndeliverable));
        this.reference.record_call_outcome(&result);
        Poll::Ready(result)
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
    use crate::fabric::{AskHandlerError, Envelope, FabricHandle, MailboxHandler, tcp_pair};
    use crate::resident::{ResidentCtx, ResidentId, ResidentService, ResidentSettings};
    use bytes::Bytes;
    use kxed_core::plugin::AppState;
    use serde::{Deserialize, Serialize};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Debug, Serialize, Deserialize)]
    struct Probe;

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

    /// 只计数而不回复的模拟远端节点，使调用确定性地以 `Timeout` 结束。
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
        use crate::resident::AppCtxResidents;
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
            missing.is_owned_local(),
            Err(crate::resident::ResidentError::Closed)
        );
    }
}
