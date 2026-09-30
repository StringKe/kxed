//! 业务持有的客户端句柄 [`ResidentRef`]。不带生命周期，可以自由跨 await
//! 点持有并 clone；克隆只复制 `Arc<ResidentService>` 与 `ResidentId`。

mod remote;
mod retry;
#[cfg(test)]
mod tests;

use crate::actor::{CallReply, Envelope, PendingCall};
use crate::error::{ResidentCallError, ResidentError};
use crate::metrics::{CallOutcome, MailboxRejectReason};
use crate::placement::Locate;
use crate::service::{active_service, ResidentService, RouteError, RouteTarget};
use crate::table::{ResidentEnvelope, ResidentHandle};
use crate::{Resident, ResidentId};
use kxed_core::{execution_origin, ExecutionOrigin};
use retry::AttemptError;
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::error::TrySendError;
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
        self.record_origin();
        let result = self.call_retrying(call, deadline).await;
        self.service.metrics().record_call(CallOutcome::of(&result));
        result
    }

    /// 单向 at-most-once 投递：本机 owner 时 `Ok` 表示已进 mailbox；远端时 `Ok` 只表示 owner 进程的传输层已收下，接收方已不是 owner 时转发恰好一跳，再不命中则丢弃并计入 `kxed_resident_notify_dropped_total`。
    /// 与 `call` 共用 `residents.call_retry` 预算，只重试确定没投递出去的 `Unavailable` 与 `Busy`，冷 key 的接管握手因此能在同一次 notify 里完成。
    /// 不参与 `kxed_resident_call_total` 与 `kxed_resident_call_retried_total`。
    pub async fn notify(&self, mut call: R::Call) -> Result<(), ResidentCallError<R::Error>> {
        self.record_origin();
        check_call_size::<R>(&call)?;
        let deadline = Instant::now() + self.service.settings().call_timeout;
        let mut schedule =
            retry::Schedule::new::<R>(self.service.settings().call_retry, &self.id, deadline);
        loop {
            let (error, returned) = match self.notify_attempt(call, deadline).await {
                Ok(()) => return Ok(()),
                Err(error) => error.retryable()?,
            };
            let Some(backoff) = schedule.next() else {
                return Err(error);
            };
            call = returned;
            tokio::time::sleep(backoff).await;
        }
    }

    /// 请求 owner 停用该实体；实体当前不存在（未激活）直接返回 `Ok(false)`，不会为了停用而冷激活一个新实例。
    /// 只作用于本机——不重定向到远端 owner，业务要停用一个当前不在本机的实体需要自行在该 owner 进程上调用。
    /// 停用请求排在已入队的调用之后，等待回复最多 `residents.call_timeout`；超时返回 `Timeout`，请求仍留在邮箱里按序生效。
    pub async fn stop(&self) -> Result<bool, ResidentCallError<R::Error>> {
        let Some(handle) = self.service.find::<R>(&self.id) else {
            return Ok(false);
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        let envelope: ResidentEnvelope = Box::new(Envelope::<R>::Stop { reply: reply_tx });
        if let Err(AttemptError::Final(error) | AttemptError::Retry(error, _)) =
            self.enqueue(&handle, envelope)
        {
            return Err(error);
        }
        match tokio::time::timeout(self.service.settings().call_timeout, reply_rx).await {
            Ok(stopped) => Ok(stopped.unwrap_or(false)),
            Err(_elapsed) => Err(ResidentCallError::Timeout),
        }
    }

    /// 这个 key 现在是否归本机。纯查询，不走接管门控、不 reserve、不装 slot，
    /// 因此不会触发冷激活；视图不可用时返回 `Unavailable` 而不是 `false`，
    /// 「不知道」与「确定不是我」对账号类业务是完全不同的结论。
    pub fn owned_locally(&self) -> Result<bool, ResidentError> {
        let digest = self.id.digest::<R>();
        let now = Instant::now();
        match self.service.placement().locate_new(&digest, now) {
            Locate::Local(_) => Ok(true),
            Locate::Foreign(_) => Ok(false),
            Locate::Degraded | Locate::LeaseExpired | Locate::Bootstrapping => {
                Err(ResidentError::Unavailable)
            }
        }
    }

    /// `#[on]` handler 在每个进程各跑一次，从中调用 Resident 会按进程数放大。
    /// 只计数不拦截：只读 call 在每个进程刷新本地缓存是合法用法，硬拦是破坏性
    /// 行为变更（`ExecutionOrigin` 是 task-local，子 spawn 也观察不到它）。
    fn record_origin(&self) {
        if execution_origin() == ExecutionOrigin::EventHandler {
            self.service.metrics().record_call_from_event();
        }
    }

    /// 有界重试全程受同一个调用 deadline 约束：重试次数没用完不代表还等得起，
    /// deadline 先到就立刻把上一次的错误交给调用方，绝不为了重试而超时。
    async fn call_retrying(
        &self,
        mut call: R::Call,
        deadline: Duration,
    ) -> Result<R::Reply, ResidentCallError<R::Error>> {
        let call_deadline = deadline_after(deadline);
        let mut schedule =
            retry::Schedule::new::<R>(self.service.settings().call_retry, &self.id, call_deadline);
        loop {
            let (error, returned) = match self.call_attempt(call, call_deadline).await {
                Ok(reply) => return Ok(reply),
                Err(error) => error.retryable()?,
            };
            let Some(backoff) = schedule.next() else {
                return Err(error);
            };
            call = returned;
            self.service.metrics().record_call_retried();
            // 退避本身就是一次让出：watch loop 因此有机会在下一次尝试之前把新
            // 视图算完并发布，否则重试只是同一份陈旧快照上的重复失败。
            tokio::time::sleep(backoff).await;
        }
    }

    /// notify 没有重定向：远端接收方自己按视图转发一跳，发送侧只重试没送出去的结局。
    async fn notify_attempt(
        &self,
        call: R::Call,
        deadline: Instant,
    ) -> Result<(), AttemptError<R>> {
        let target = match resolve_route::<R>(&self.service, &self.id, deadline).await {
            Ok(target) => target,
            Err(error) => return Err(retry::classify(error, call)),
        };
        let node = match target {
            RouteTarget::Local(handle) => {
                return self.enqueue(&handle, Box::new(Envelope::<R>::Notify { call }))
            }
            RouteTarget::Foreign(node) => node,
        };
        let Some(fabric) = self.service.fabric() else {
            return Err(AttemptError::Retry(ResidentCallError::Unavailable, call));
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(AttemptError::Final(ResidentCallError::Timeout));
        }
        remote::notify::<R>(fabric, node, &self.id, &call, remaining)
            .await
            .map_err(|error| retry::classify(error, call))
    }

    /// 重定向循环：`route()` 的「判定」与「选目标」共享同一次视图快照（见 `service::route`）；
    /// 只在收到 `NotOwner` 或对端已退休、session 未建立时立刻重新 `route`，背压按 `Busy` 交给外层退避，
    /// `Timeout` 永远终局，全程共享同一个 `deadline`。
    async fn call_attempt(
        &self,
        call: R::Call,
        call_deadline: Instant,
    ) -> Result<R::Reply, AttemptError<R>> {
        if let Err(error) = check_call_size::<R>(&call) {
            return Err(AttemptError::Final(error));
        }
        let mut redirects_left = self.service.settings().placement_max_redirects;
        loop {
            // 已过期的调用不再选路：`route` 会冷激活实体并占用 slot，而这次调用注定返回 `Timeout`。
            if Instant::now() >= call_deadline {
                return Err(AttemptError::Final(ResidentCallError::Timeout));
            }
            // `resolve_route` 可能因为等待 `primed` 而消耗掉 deadline 里的一
            // 部分时间，因此 `remaining` 必须在它返回之后重新计算。
            let target = match resolve_route::<R>(&self.service, &self.id, call_deadline).await {
                Ok(target) => target,
                Err(error) => return Err(retry::classify(error, call)),
            };
            let remaining = call_deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(AttemptError::Final(ResidentCallError::Timeout));
            }
            match target {
                RouteTarget::Local(handle) => {
                    return self.call_local(handle, call, remaining).await
                }
                RouteTarget::Foreign(node) => {
                    let Some(fabric) = self.service.fabric() else {
                        return Err(AttemptError::Retry(ResidentCallError::Unavailable, call));
                    };
                    match remote::call::<R>(fabric, node, &self.id, &call, remaining).await {
                        remote::RemoteCallOutcome::Result(result) => {
                            return result.map_err(|error| retry::classify(error, call))
                        }
                        remote::RemoteCallOutcome::Backpressure => {
                            return Err(AttemptError::Retry(ResidentCallError::Busy, call))
                        }
                        remote::RemoteCallOutcome::Redirect => {
                            if redirects_left == 0 {
                                return Err(AttemptError::Retry(
                                    ResidentCallError::Unavailable,
                                    call,
                                ));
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
    ) -> Result<R::Reply, AttemptError<R>> {
        let (reply_tx, reply_rx) = oneshot::channel();
        let envelope: ResidentEnvelope =
            Box::new(Envelope::<R>::Call(PendingCall::new(call, reply_tx)));
        self.enqueue(&handle, envelope)?;
        // 调用已经进了 owner 的邮箱：只有 actor 交回的调用证明 handler 没见过它，
        // 其余结局都可能已经执行，不能再重试。
        match tokio::time::timeout(deadline, reply_rx).await {
            Err(_elapsed) => Err(AttemptError::Final(ResidentCallError::Timeout)),
            Ok(Err(_reply_dropped)) => Err(AttemptError::Final(ResidentCallError::Interrupted)),
            Ok(Ok(CallReply::Done(result))) => result.map_err(AttemptError::Final),
            Ok(Ok(CallReply::Returned(error, call))) => Err(AttemptError::Retry(error, call)),
        }
    }

    fn enqueue(
        &self,
        handle: &ResidentHandle,
        envelope: ResidentEnvelope,
    ) -> Result<(), AttemptError<R>> {
        let (error, reason, rejected) = match handle.inbox.try_send(envelope) {
            Ok(()) => return Ok(()),
            Err(TrySendError::Full(rejected)) => {
                (ResidentCallError::Busy, MailboxRejectReason::Full, rejected)
            }
            Err(TrySendError::Closed(rejected)) => (
                ResidentCallError::Unavailable,
                MailboxRejectReason::Closed,
                rejected,
            ),
        };
        self.service.metrics().record_mailbox_reject(reason);
        Err(retry::recover_local::<R>(error, rejected))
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

/// `call_until` 的截止时间由业务传入，`Duration::MAX` 常被当作「不设截止」；
/// `Instant + Duration` 溢出会在调用方 task 里 panic。夹到 30 年，剩余时长
/// 再传给 Fabric `ask` 做一次加法也不会溢出。
fn deadline_after(budget: Duration) -> Instant {
    const FAR_FUTURE: Duration = Duration::from_secs(30 * 365 * 24 * 60 * 60);
    Instant::now() + budget.min(FAR_FUTURE)
}

fn check_call_size<R: Resident>(call: &R::Call) -> Result<(), ResidentCallError<R::Error>> {
    match postcard::experimental::serialized_size(call) {
        Ok(size) if size <= R::MAX_ENCODED_CALL_BYTES => Ok(()),
        Ok(_) => Err(ResidentCallError::TooLarge),
        Err(_) => Err(ResidentCallError::Codec),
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
