//! 已确认 service 已安装、id 合法的一次调用目标：重定向循环、有界重试与本机投递。

use super::remote;
use super::retry::{self, AttemptError};
use super::support::{check_call_size, deadline_after, resolve_route};
use crate::resident::actor::{CallReply, Envelope, PendingCall};
use crate::resident::error::{ResidentCallError, ResidentError};
use crate::resident::metrics::MailboxRejectReason;
use crate::resident::placement::Locate;
use crate::resident::service::{ResidentService, RouteTarget};
use crate::resident::table::{MailboxPermit, ResidentEnvelope, ResidentHandle};
use crate::resident::{Resident, ResidentId};
use kxed_core::{ExecutionOrigin, execution_origin};
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::oneshot;
use tokio::time::Instant;

pub(super) struct Target<'a, R: Resident> {
    pub(super) service: &'a Arc<ResidentService>,
    id: &'a ResidentId,
    _marker: PhantomData<fn() -> R>,
}

impl<'a, R: Resident> Target<'a, R> {
    pub(super) fn new(service: &'a Arc<ResidentService>, id: &'a ResidentId) -> Self {
        Self {
            service,
            id,
            _marker: PhantomData,
        }
    }

    pub(super) async fn notify_raw(
        &self,
        mut call: R::Call,
    ) -> Result<(), ResidentCallError<R::Error>> {
        self.record_origin();
        let encoded_len = check_call_size::<R>(&call)?;
        let deadline = Instant::now() + self.service.settings().call_timeout;
        let mut schedule =
            retry::Schedule::new::<R>(self.service.settings().call_retry, self.id, deadline);
        loop {
            let (error, returned) = match self.notify_attempt(call, encoded_len, deadline).await {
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

    pub(super) async fn stop(&self) -> Result<bool, ResidentCallError<R::Error>> {
        let Some(handle) = self.service.find::<R>(self.id) else {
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

    pub(super) fn is_owned_local(&self) -> Result<bool, ResidentError> {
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

    /// 本机拥有且未激活时走一次冷激活，不投递消息；不归本机时返回 `Ok(false)`。
    pub(super) async fn ensure_active(&self) -> Result<bool, ResidentCallError<R::Error>> {
        self.record_origin();
        let deadline = deadline_after(self.service.settings().call_timeout);
        match resolve_route::<R>(self.service, self.id, 0, deadline).await? {
            RouteTarget::Local(handle, budget) => {
                drop((handle, budget));
                Ok(true)
            }
            RouteTarget::Foreign(_) => Ok(false),
        }
    }

    /// 每进程订阅 `#[on(E, every_process)]` 在每个进程各跑一次，从中调用 Resident 会按进程数放大。
    /// 只计数不拦截：只读 call 在每个进程刷新本地缓存是合法用法（`ExecutionOrigin` 是 task-local，子 spawn 也观察不到它）。
    pub(super) fn record_origin(&self) {
        if execution_origin() == ExecutionOrigin::EventHandler {
            self.service.metrics().record_call_from_event();
        }
    }

    /// 有界重试全程受同一次调用 `deadline` 约束；退避将越过截止时刻时立即返回上次错误，避免无意义等待至超时。
    pub(super) async fn call_retrying(
        &self,
        mut call: R::Call,
        deadline: Duration,
    ) -> Result<R::Reply, ResidentCallError<R::Error>> {
        let call_deadline = deadline_after(deadline);
        let mut schedule =
            retry::Schedule::new::<R>(self.service.settings().call_retry, self.id, call_deadline);
        loop {
            let (error, returned) = match self.call_attempt(call, call_deadline).await {
                Ok(reply) => return Ok(reply),
                Err(error) => error.retryable()?,
            };
            let Some(backoff) = schedule.next() else {
                return Err(error);
            };
            call = returned;
            self.service.metrics().record_call_retry();
            // 退避休眠让出调度，使放置监控循环能在下次尝试前重算并发布新视图。
            tokio::time::sleep(backoff).await;
        }
    }

    /// notify 没有重定向：远端接收方自己按视图转发一跳，发送侧只重试没送出去的结局。
    async fn notify_attempt(
        &self,
        call: R::Call,
        encoded_len: usize,
        deadline: Instant,
    ) -> Result<(), AttemptError<R>> {
        let target = match resolve_route::<R>(self.service, self.id, encoded_len, deadline).await {
            Ok(target) => target,
            Err(error) => return Err(retry::classify(error, call)),
        };
        let node = match target {
            RouteTarget::Local(handle, budget) => {
                let envelope = Envelope::<R>::Notify {
                    call,
                    _budget: Some(budget),
                    span: tracing::Span::current(),
                };
                return self.enqueue(&handle, Box::new(envelope));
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
        remote::notify::<R>(fabric, node, self.id, &call, remaining)
            .await
            .map_err(|error| retry::classify(error, call))
    }

    /// 重定向循环：`route()` 的「判定」与「选目标」共享同一次视图快照（见 `service::route`）；收到 `NotOwner` 或对端不可达且视图已变才立刻重新 `route`，视图未变的按 `Unavailable`、背压按 `Busy` 交给外层退避。
    /// `Timeout` 永远终局，全程共享同一个 `deadline`。
    async fn call_attempt(
        &self,
        call: R::Call,
        call_deadline: Instant,
    ) -> Result<R::Reply, AttemptError<R>> {
        let encoded_len = match check_call_size::<R>(&call) {
            Ok(len) => len,
            Err(error) => return Err(AttemptError::Final(error)),
        };
        let mut redirects_left = self.service.settings().placement_max_redirects;
        loop {
            // 已过期的调用直接返回 `Timeout`，避免触发无谓的冷激活。
            if Instant::now() >= call_deadline {
                return Err(AttemptError::Final(ResidentCallError::Timeout));
            }
            let epoch = self.service.placement_epoch();
            // `resolve_route` 可能在等待 `primed` 上消耗时间，返回后须重新计算剩余预算。
            let routed =
                resolve_route::<R>(self.service, self.id, encoded_len, call_deadline).await;
            let target = match routed {
                Ok(target) => target,
                Err(error) => return Err(retry::classify(error, call)),
            };
            let remaining = call_deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(AttemptError::Final(ResidentCallError::Timeout));
            }
            let node = match target {
                RouteTarget::Local(handle, budget) => {
                    return self.call_local(handle, budget, call, call_deadline).await;
                }
                RouteTarget::Foreign(node) => node,
            };
            let Some(fabric) = self.service.fabric() else {
                return Err(AttemptError::Retry(ResidentCallError::Unavailable, call));
            };
            match remote::call::<R>(fabric, node, self.id, &call, remaining).await {
                remote::RemoteCallOutcome::Result(result) => {
                    return result.map_err(|error| retry::classify(error, call));
                }
                remote::RemoteCallOutcome::Backpressure => {
                    return Err(AttemptError::Retry(ResidentCallError::Busy, call));
                }
                remote::RemoteCallOutcome::Redirect | remote::RemoteCallOutcome::Unreachable
                    if self.service.placement_epoch() == epoch || redirects_left == 0 =>
                {
                    return Err(AttemptError::Retry(ResidentCallError::Unavailable, call));
                }
                remote::RemoteCallOutcome::Redirect | remote::RemoteCallOutcome::Unreachable => {
                    redirects_left -= 1;
                    self.service.metrics().record_redirect();
                }
            }
        }
    }

    async fn call_local(
        &self,
        handle: ResidentHandle,
        budget: MailboxPermit,
        call: R::Call,
        deadline: Instant,
    ) -> Result<R::Reply, AttemptError<R>> {
        let (reply_tx, reply_rx) = oneshot::channel();
        let envelope: ResidentEnvelope = Box::new(Envelope::<R>::Call(
            PendingCall::new(call, reply_tx).with_budget(budget),
        ));
        self.enqueue(&handle, envelope)?;
        // 入队后仅被 actor 显式退回（`Returned`）的调用确定未进入 `handle` 可安全重试，其余结局均为终局。
        match tokio::time::timeout_at(deadline, reply_rx).await {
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
