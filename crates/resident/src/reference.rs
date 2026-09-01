//! 业务持有的客户端句柄 [`ResidentRef`]。不带生命周期，可以自由跨 await
//! 点持有并 clone；克隆只复制 `Arc<ResidentService>` 与 `ResidentId`。

use crate::actor::Envelope;
use crate::error::{ResidentCallError, ResidentError};
use crate::metrics::CallOutcome;
use crate::service::{active_service, ResidentService};
use crate::table::{ResidentEnvelope, ResidentHandle};
use crate::{Resident, ResidentId};
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;

/// 指向一个具体 Resident 实例的客户端句柄；私有字段只包含
/// `ResidentId` 与 `Arc<ResidentService>`，不携带 `NodeId` 或 `Dest`。
pub struct ResidentRef<R: Resident> {
    service: Arc<ResidentService>,
    id: ResidentId,
    _marker: PhantomData<fn() -> R>,
}

impl<R: Resident> ResidentRef<R> {
    /// 从进程内安装的 `ACTIVE` `ResidentService` 构造；service 未安装时返回
    /// [`ResidentError::Closed`]。
    pub fn new(id: ResidentId) -> Result<Self, ResidentError> {
        Ok(Self::from_service(active_service()?, id))
    }

    pub(crate) fn from_service(service: Arc<ResidentService>, id: ResidentId) -> Self {
        Self {
            service,
            id,
            _marker: PhantomData,
        }
    }

    /// 当前指向的实体标识。
    pub fn id(&self) -> &ResidentId {
        &self.id
    }

    /// 用 `residents.call_timeout` 作为默认截止时间。
    pub async fn call(&self, call: R::Call) -> Result<R::Reply, ResidentCallError<R::Error>> {
        self.call_until(call, self.service.settings().call_timeout)
            .await
    }

    pub async fn call_until(
        &self,
        call: R::Call,
        deadline: Duration,
    ) -> Result<R::Reply, ResidentCallError<R::Error>> {
        let result = self.call_inner(call, deadline).await;
        self.service.metrics().record_call(outcome_of(&result));
        result
    }

    /// 单向投递：`Ok` 只表示 owner 已把调用放进 mailbox，不表示已经执行；
    /// 也不等待任何结果，因此不参与 `kxed_resident_call_total` 计数——那个
    /// 指标只描述 `call_until` 的执行结局，notify 从不拥有一个执行结局。
    pub async fn notify(&self, call: R::Call) -> Result<(), ResidentCallError<R::Error>> {
        check_call_size::<R>(&call)?;
        let handle = self
            .service
            .resolve::<R>(&self.id)
            .map_err(map_resident_error)?;
        let envelope: ResidentEnvelope = Box::new(Envelope::<R>::Notify { call });
        send_envelope::<R>(&handle, envelope, &self.service)
    }

    /// 请求 owner 停用该实体；实体当前不存在（未激活）直接返回 `Ok(false)`，
    /// 不会为了停用而冷激活一个新实例。
    pub async fn stop(&self) -> Result<bool, ResidentCallError<R::Error>> {
        let Some(handle) = self.service.find::<R>(&self.id) else {
            return Ok(false);
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        let envelope: ResidentEnvelope = Box::new(Envelope::<R>::Stop { reply: reply_tx });
        send_envelope::<R>(&handle, envelope, &self.service)?;
        Ok(reply_rx.await.unwrap_or(false))
    }

    async fn call_inner(
        &self,
        call: R::Call,
        deadline: Duration,
    ) -> Result<R::Reply, ResidentCallError<R::Error>> {
        check_call_size::<R>(&call)?;
        let handle = self
            .service
            .resolve::<R>(&self.id)
            .map_err(map_resident_error)?;
        let (reply_tx, reply_rx) = oneshot::channel();
        let envelope: ResidentEnvelope = Box::new(Envelope::<R>::Call {
            call,
            reply: reply_tx,
        });
        send_envelope::<R>(&handle, envelope, &self.service)?;
        match tokio::time::timeout(deadline, reply_rx).await {
            Err(_elapsed) => Err(ResidentCallError::Timeout),
            Ok(Err(_actor_gone)) => Err(ResidentCallError::Panic),
            Ok(Ok(result)) => result,
        }
    }
}

impl<R: Resident> Clone for ResidentRef<R> {
    fn clone(&self) -> Self {
        Self {
            service: self.service.clone(),
            id: self.id.clone(),
            _marker: PhantomData,
        }
    }
}

fn check_call_size<R: Resident>(call: &R::Call) -> Result<(), ResidentCallError<R::Error>> {
    match postcard::experimental::serialized_size(call) {
        Ok(size) if size <= R::MAX_ENCODED_CALL_BYTES => Ok(()),
        Ok(_) => Err(ResidentCallError::TooLarge),
        Err(_) => Err(ResidentCallError::Codec),
    }
}

fn send_envelope<R: Resident>(
    handle: &ResidentHandle,
    envelope: ResidentEnvelope,
    service: &ResidentService,
) -> Result<(), ResidentCallError<R::Error>> {
    use crate::metrics::MailboxRejectReason;
    use tokio::sync::mpsc::error::TrySendError;

    match handle.inbox.try_send(envelope) {
        Ok(()) => Ok(()),
        Err(TrySendError::Full(_)) => {
            service
                .metrics()
                .record_mailbox_reject(MailboxRejectReason::Full);
            Err(ResidentCallError::Busy)
        }
        Err(TrySendError::Closed(_)) => {
            service
                .metrics()
                .record_mailbox_reject(MailboxRejectReason::Closed);
            Err(ResidentCallError::Unavailable)
        }
    }
}

fn map_resident_error<E>(error: ResidentError) -> ResidentCallError<E> {
    match error {
        ResidentError::Closed => ResidentCallError::Closed,
        ResidentError::Unavailable => ResidentCallError::Unavailable,
        ResidentError::Busy => ResidentCallError::Busy,
        ResidentError::NotRegistered => ResidentCallError::NotRegistered,
        ResidentError::StateMissing(_) => ResidentCallError::Unavailable,
    }
}

fn outcome_of<T, E>(result: &Result<T, ResidentCallError<E>>) -> CallOutcome {
    match result {
        Ok(_) => CallOutcome::Ok,
        Err(ResidentCallError::Business(_)) => CallOutcome::Business,
        Err(ResidentCallError::Activate(_)) => CallOutcome::Activate,
        Err(ResidentCallError::Unavailable) => CallOutcome::Unavailable,
        Err(ResidentCallError::Busy) => CallOutcome::Busy,
        Err(ResidentCallError::Superseded) => CallOutcome::Superseded,
        Err(ResidentCallError::Timeout) => CallOutcome::Timeout,
        Err(ResidentCallError::TooLarge) => CallOutcome::TooLarge,
        Err(ResidentCallError::Codec) => CallOutcome::Codec,
        // `resolve()` 在本 slice 只会产出 Closed/Busy；NotRegistered 属于
        // wire 分发校验，本地泛型调用路径永远不会构造它，这里只是满足
        // 穷举匹配，折叠到语义最接近的 Closed。
        Err(ResidentCallError::NotRegistered) => CallOutcome::Closed,
        Err(ResidentCallError::Closed) => CallOutcome::Closed,
        Err(ResidentCallError::Panic) => CallOutcome::Panic,
    }
}
