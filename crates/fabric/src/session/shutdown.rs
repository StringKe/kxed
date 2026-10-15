use super::{CloseReason, PeerSession, SessionDepartureHook, SessionShutdownGuard, SessionTask};
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::Ordering;
use std::time::Instant;
use tokio::task::AbortHandle;

impl PeerSession {
    pub fn abort(&self) {
        self.aborted.store(true, Ordering::Release);
        self.close_queues(CloseReason::Shutdown);
        drop(std::mem::take(&mut *self.tasks.lock()));
    }

    /// 优雅退出的第一步：让 writer 在关闭这条 session 之前写出一帧 Departing。
    /// abort 与 emergency stop 不走这里，对端只能看到 EOF 并按 membership 判死。
    pub(crate) fn announce_departure(&self) {
        if self.is_closed() || self.aborted.load(Ordering::Acquire) {
            return;
        }
        self.departure_pending.store(true, Ordering::Release);
        self.control_notify.notify_waiters();
    }

    /// Fabric 停机时 plugin 已全部停止，排队中尚未开始的远端 ask 不会再执行：关掉本 session 的执行额度，
    /// 让它们立即回 `Reject::Closed`，对端按 never-delivered 改投；拖到 session 关闭只剩 EOF，
    /// 对端只能结算成 Interrupted。已在执行的 handler 不受影响。
    pub(crate) fn refuse_queued_asks(&self) {
        self.ask_lanes.close();
    }

    pub(super) fn take_pending_departure(&self) -> bool {
        self.departure_pending.swap(false, Ordering::AcqRel)
    }

    pub(super) fn finish_departure(&self) {
        self.departure_done.notify_waiters();
    }

    /// 等 Departing 真正落到 socket。writer 被强制回收之前不等这一帧，
    /// 对端就只剩 EOF，退出信号等于没发。
    pub(crate) async fn departure_flushed(&self) {
        loop {
            let flushed = std::pin::pin!(self.departure_done.notified());
            if !self.departure_pending.load(Ordering::Acquire) || self.is_closed() {
                return;
            }
            flushed.await;
        }
    }

    /// 发过 Departing 的对端恒不接纳：membership 更新仍按 gossip 里尚未翻假的 accepting 调用这里。
    /// 先写再复核离开位，与 `mark_peer_departed` 先置离开位再清零同为 SeqCst，并发时不会留下真。
    pub(crate) fn set_peer_accepting(&self, accepting: bool) {
        self.peer_accepting.store(accepting, Ordering::SeqCst);
        if accepting && self.peer_departed.load(Ordering::SeqCst) {
            self.peer_accepting.store(false, Ordering::SeqCst);
        }
    }

    pub(crate) fn mark_peer_departed(&self) {
        self.peer_departed.store(true, Ordering::SeqCst);
        self.set_peer_accepting(false);
        self.notify_departure_hook();
    }

    pub(crate) fn peer_departed(&self) -> bool {
        self.peer_departed.load(Ordering::Acquire)
    }

    /// 安装期才拿得到 handle 级的记账入口，此前到达的 Departing 靠这里补记。
    pub(crate) fn set_departure_hook(&self, hook: SessionDepartureHook) {
        let _ = self.departure_hook.set(hook);
        if self.peer_departed() {
            self.notify_departure_hook();
        }
    }

    fn notify_departure_hook(&self) {
        if let Some(hook) = self.departure_hook.get() {
            hook(self.peer, self.generation);
        }
    }

    pub async fn shutdown(&self) {
        self.shutdown_until(None).await;
    }

    pub(crate) async fn shutdown_by(&self, deadline: Instant) -> bool {
        self.shutdown_until(Some(deadline)).await
    }

    async fn shutdown_until(&self, deadline: Option<Instant>) -> bool {
        self.close(CloseReason::Shutdown);
        let mut guard = SessionShutdownGuard {
            session: self,
            armed: true,
        };
        let mut forced = false;
        loop {
            let tasks = std::mem::take(&mut *self.tasks.lock());
            if tasks.is_empty() {
                break;
            }
            forced |= drain_session_tasks(self, tasks, deadline, forced).await;
        }
        self.ask_tasks.wait().await;
        guard.armed = false;
        !forced
    }
}

async fn drain_session_tasks(
    session: &PeerSession,
    tasks: HashMap<u64, SessionTask>,
    deadline: Option<Instant>,
    force_now: bool,
) -> bool {
    let aborts = tasks
        .values()
        .map(|task| task.abort.clone())
        .collect::<Vec<_>>();
    let mut pending = tasks
        .into_values()
        .map(SessionTask::shutdown)
        .collect::<FuturesUnordered<_>>();
    if force_now {
        force_session_tasks(session, &aborts, &mut pending).await;
        return true;
    }
    let Some(deadline) = deadline else {
        while pending.next().await.is_some() {}
        return false;
    };
    let timeout = tokio::time::sleep_until(deadline.into());
    tokio::pin!(timeout);
    loop {
        tokio::select! {
            biased;
            _ = &mut timeout => {
                force_session_tasks(session, &aborts, &mut pending).await;
                return true;
            }
            result = pending.next() => if result.is_none() {
                return false;
            }
        }
    }
}

async fn force_session_tasks(
    session: &PeerSession,
    aborts: &[AbortHandle],
    pending: &mut FuturesUnordered<impl Future<Output = ()>>,
) {
    session.aborted.store(true, Ordering::Release);
    for abort in aborts {
        abort.abort();
    }
    while pending.next().await.is_some() {}
    let late = std::mem::take(&mut *session.tasks.lock());
    let mut late = late
        .into_values()
        .map(SessionTask::force_shutdown)
        .collect::<FuturesUnordered<_>>();
    while late.next().await.is_some() {}
}
