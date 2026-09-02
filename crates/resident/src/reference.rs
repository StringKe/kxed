//! 业务持有的客户端句柄 [`ResidentRef`]。不带生命周期，可以自由跨 await
//! 点持有并 clone；克隆只复制 `Arc<ResidentService>` 与 `ResidentId`。

mod remote;
#[cfg(test)]
mod tests;

use crate::actor::Envelope;
use crate::error::{ResidentCallError, ResidentError};
use crate::metrics::CallOutcome;
use crate::service::{active_service, ResidentService, RouteError, RouteTarget};
use crate::table::{ResidentEnvelope, ResidentHandle};
use crate::{Resident, ResidentId};
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;
use tokio::time::Instant;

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

    /// 单向 at-most-once 投递：本机 owner 时 `Ok` 表示已进 mailbox；远端时 `Ok` 只表示 owner 进程的传输层已收下。
    /// 视图切换窗口内接收方若已不是 owner，会转发恰好一跳，再不命中则丢弃并计入 `kxed_resident_notify_dropped_total`。
    /// 不参与 `kxed_resident_call_total`。
    pub async fn notify(&self, call: R::Call) -> Result<(), ResidentCallError<R::Error>> {
        check_call_size::<R>(&call)?;
        let deadline = Instant::now() + self.service.settings().call_timeout;
        match resolve_route::<R>(&self.service, &self.id, deadline).await? {
            RouteTarget::Local(handle) => {
                let envelope: ResidentEnvelope = Box::new(Envelope::<R>::Notify { call });
                send_envelope::<R>(&handle, envelope, &self.service)
            }
            RouteTarget::Foreign(node) => {
                let fabric = self
                    .service
                    .fabric()
                    .ok_or(ResidentCallError::Unavailable)?;
                remote::notify::<R>(
                    fabric,
                    node,
                    &self.id,
                    call,
                    self.service.settings().call_timeout,
                )
                .await
            }
        }
    }

    /// 请求 owner 停用该实体；实体当前不存在（未激活）直接返回 `Ok(false)`，
    /// 不会为了停用而冷激活一个新实例。只作用于本机——不重定向到远端
    /// owner，业务要停用一个当前不在本机的实体需要自行在该 owner 进程上调用。
    pub async fn stop(&self) -> Result<bool, ResidentCallError<R::Error>> {
        let Some(handle) = self.service.find::<R>(&self.id) else {
            return Ok(false);
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        let envelope: ResidentEnvelope = Box::new(Envelope::<R>::Stop { reply: reply_tx });
        send_envelope::<R>(&handle, envelope, &self.service)?;
        Ok(reply_rx.await.unwrap_or(false))
    }

    /// 重定向循环：`route()` 的「判定」与「选目标」共享同一次视图快照
    /// （见 `service.rs::route`）；这里只在收到 `NotOwner` 或远端传输层拒
    /// 绝时重新 `route` 一次，`Timeout` 永远终局，全程共享同一个 `deadline`。
    async fn call_inner(
        &self,
        call: R::Call,
        deadline: Duration,
    ) -> Result<R::Reply, ResidentCallError<R::Error>> {
        check_call_size::<R>(&call)?;
        let started = tokio::time::Instant::now();
        let call_deadline = started + deadline;
        let mut redirects_left = self.service.settings().placement_max_redirects;
        loop {
            if started.elapsed() >= deadline {
                return Err(ResidentCallError::Timeout);
            }
            // `resolve_route` 可能因为等待 `primed` 而消耗掉 deadline 里的一
            // 部分时间，因此 `remaining` 必须在它返回之后重新计算，不能沿用
            // loop 顶部的旧值。
            let target = resolve_route::<R>(&self.service, &self.id, call_deadline).await?;
            let remaining = match deadline.checked_sub(started.elapsed()) {
                Some(remaining) if !remaining.is_zero() => remaining,
                _ => return Err(ResidentCallError::Timeout),
            };
            match target {
                RouteTarget::Local(handle) => {
                    return self.call_local(handle, call, remaining).await
                }
                RouteTarget::Foreign(node) => {
                    let Some(fabric) = self.service.fabric() else {
                        return Err(ResidentCallError::Unavailable);
                    };
                    match remote::call::<R>(fabric, node, &self.id, &call, remaining).await {
                        remote::RemoteCallOutcome::Result(result) => return result,
                        remote::RemoteCallOutcome::Redirect => {
                            if redirects_left == 0 {
                                return Err(ResidentCallError::Unavailable);
                            }
                            redirects_left -= 1;
                            self.service.metrics().record_redirect();
                        }
                    }
                }
            }
        }
    }

    async fn call_local(
        &self,
        handle: ResidentHandle,
        call: R::Call,
        deadline: Duration,
    ) -> Result<R::Reply, ResidentCallError<R::Error>> {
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

/// `route()` 与「等 primed」的唯一交汇点：`Bootstrapping` 不是终局，在
/// `deadline` 内等放置视图完成首次刷新后重新 `route`，deadline 到了仍未
/// primed 才是真正的 `Unavailable`。非集群路径恒为 `Local`，不会走到等待。
async fn resolve_route<R: Resident>(
    service: &Arc<ResidentService>,
    id: &ResidentId,
    deadline: Instant,
) -> Result<RouteTarget, ResidentCallError<R::Error>> {
    loop {
        match service.route::<R>(id) {
            Ok(target) => return Ok(target),
            Err(RouteError::Resident(error)) => return Err(map_resident_error(error)),
            Err(RouteError::Bootstrapping) => {
                if !service.placement().wait_primed(deadline).await {
                    return Err(ResidentCallError::Unavailable);
                }
            }
        }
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
        Err(ResidentCallError::Interrupted) => CallOutcome::Interrupted,
        Err(ResidentCallError::TooLarge) => CallOutcome::TooLarge,
        Err(ResidentCallError::Codec) => CallOutcome::Codec,
        Err(ResidentCallError::NotRegistered) => CallOutcome::NotRegistered,
        Err(ResidentCallError::Closed) => CallOutcome::Closed,
        Err(ResidentCallError::Panic) => CallOutcome::Panic,
    }
}
