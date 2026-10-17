use crate::handle::{
    drain_tasks, emergency_stop_inner, FabricHandle, FabricShutdownGuard, Inner,
    MembershipProjection, OwnedSessions,
};
use crate::session::{CloseReason, PeerSession, SessionDepartureHook};
use crate::types::{AckError, AskError, NodeId};
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Departing 只是一次 socket 写，给它一个与 shutdown deadline 无关的小预算：
/// 写不出去说明链路已经堵死，对端反正也只能靠 membership 判死。
const DEPARTURE_FLUSH: Duration = Duration::from_millis(50);

impl FabricHandle {
    /// 零期限的强制关闭：不等入站 handler、排队的应答与拒绝帧和 session 收尾，在途 ask 结算为 `Interrupted`。
    /// 正常停机用 [`FabricHandle::shutdown_by`] 给出期限。
    pub async fn shutdown(&self) {
        self.shutdown_until(Some(Instant::now())).await;
    }

    pub async fn shutdown_by(&self, deadline: Instant) -> bool {
        self.shutdown_until(Some(deadline)).await
    }

    async fn shutdown_until(&self, deadline: Option<Instant>) -> bool {
        let _shutdown_lock = self.inner.shutdown_lock.lock().await;
        if self.inner.shutdown_done.load(Ordering::Acquire) {
            return self.inner.shutdown_graceful.load(Ordering::Acquire);
        }
        let mut guard = FabricShutdownGuard {
            inner: &self.inner,
            armed: true,
        };
        self.begin_shutdown();
        self.inner.membership_epoch_tx.lock().take();
        flush_departures(&self.inner).await;

        let mut graceful = wait_fabric_inbound(&self.inner, deadline).await;
        self.inner.ask_handlers.close();
        self.inner.local_ask_tasks.close();
        self.inner.close_notify.notify_waiters();
        close_fabric_sessions(&self.inner);
        drain_tasks(&self.inner).await;
        // 等执行额度的本机 ask 收到关闭信号后可能还没来得及回 Closed 就被 abort。
        self.inner.asks.fail_unstarted_local(AskError::Closed);
        self.inner.local_ask_tasks.wait().await;
        graceful &= deadline.is_none_or(|deadline| Instant::now() < deadline);

        let sessions = take_fabric_sessions(&self.inner);
        graceful &= shutdown_fabric_sessions(&sessions, deadline).await;
        self.inner.metrics.sessions.store(0, Ordering::Relaxed);
        self.inner.asks.fail_all(AskError::Interrupted);
        self.inner.acks.fail_all(AckError::Interrupted);

        let membership = self.inner.membership.lock().take();
        if let Some(membership) = membership {
            let (result, stopped_gracefully) = match deadline {
                Some(deadline) => membership.shutdown_by(deadline).await,
                None => (membership.shutdown().await, true),
            };
            graceful &= stopped_gracefully;
            if let Err(error) = result {
                tracing::warn!(error = %error, "fabric membership shutdown failed");
            }
        }
        self.inner
            .shutdown_graceful
            .store(graceful, Ordering::Release);
        self.inner.shutdown_done.store(true, Ordering::Release);
        guard.armed = false;
        graceful
    }

    pub fn emergency_stop(&self) {
        emergency_stop_inner(&self.inner);
    }

    /// 对端已宣告 Departing 后关闭的 session 视为已清理：它不会再消费任何帧，
    /// 重试只会把调用方的期限耗光。generation 变了说明是新一代，记录作废。
    pub fn has_peer_departed(&self, peer: NodeId) -> bool {
        self.inner
            .departed_peers
            .lock()
            .get(&peer)
            .is_some_and(|departed| {
                self.live_node_generation(peer)
                    .is_none_or(|current| current == *departed)
            })
    }

    /// 离开视图的成员不再是任何清理帧的目标，记录跟着 membership 一起收走。
    pub(in crate::handle) fn retain_departed_peers(&self, members: &MembershipProjection) {
        self.inner
            .departed_peers
            .lock()
            .retain(|node, _| members.contains_key(node));
    }

    pub fn begin_shutdown(&self) {
        self.inner.inbound.close();
        self.inner.closed.store(true, Ordering::Release);
        for session in self.inner.sessions.lock().values() {
            session.announce_departure();
            session.close_outbound();
            session.refuse_queued_asks();
            session.pause_app(false);
        }
        for session in self.inner.retired_sessions.lock().iter() {
            session.close_outbound();
            session.refuse_queued_asks();
            session.pause_app(false);
        }
    }
}

pub(in crate::handle) fn session_departure_hook(inner: &Arc<Inner>) -> SessionDepartureHook {
    let inner = Arc::downgrade(inner);
    Arc::new(move |peer, generation| {
        if let Some(inner) = inner.upgrade() {
            let previous = inner.departed_peers.lock().insert(peer, generation);
            if previous != Some(generation) {
                lower_peak_after_departure(&inner);
            }
        }
    })
}

/// 优雅离开是计划内缩容：高水位跟着降一格，滚动更新与缩容后 undersized 告警自行回落。
/// crash、分区与 SIGKILL 不发 Departing，高水位保持，少数派一侧的告警照常成立。
fn lower_peak_after_departure(inner: &Inner) {
    let lowered = inner
        .peak_observed_nodes
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |peak| {
            Some(peak.saturating_sub(1).max(1))
        })
        .map_or(1, |peak| peak.saturating_sub(1).max(1));
    inner
        .metrics
        .peak_live_nodes
        .store(lowered, Ordering::Relaxed);
}

async fn flush_departures(inner: &Inner) {
    let sessions: Vec<Arc<PeerSession>> = inner.sessions.lock().values().cloned().collect();
    if sessions.is_empty() {
        return;
    }
    let mut pending = sessions
        .iter()
        .map(|session| session.departure_flushed())
        .collect::<FuturesUnordered<_>>();
    let _ = tokio::time::timeout(DEPARTURE_FLUSH, async {
        while pending.next().await.is_some() {}
    })
    .await;
}

async fn wait_fabric_inbound(inner: &Inner, deadline: Option<Instant>) -> bool {
    match deadline {
        Some(deadline) => tokio::time::timeout_at(deadline.into(), inner.inbound.wait_idle())
            .await
            .is_ok(),
        None => {
            inner.inbound.wait_idle().await;
            true
        }
    }
}

fn close_fabric_sessions(inner: &Inner) {
    for session in inner.sessions.lock().values() {
        session.close(CloseReason::Shutdown);
    }
    for session in inner.retired_sessions.lock().iter() {
        session.close(CloseReason::Shutdown);
    }
}

fn take_fabric_sessions(inner: &Inner) -> OwnedSessions {
    let mut sessions = inner
        .sessions
        .lock()
        .drain()
        .map(|(_, session)| session)
        .collect::<Vec<_>>();
    sessions.extend(std::mem::take(&mut *inner.retired_sessions.lock()));
    OwnedSessions { sessions }
}

async fn shutdown_fabric_sessions(sessions: &OwnedSessions, deadline: Option<Instant>) -> bool {
    let mut pending = sessions
        .sessions
        .iter()
        .map(|session| async move {
            match deadline {
                Some(deadline) => session.shutdown_by(deadline).await,
                None => {
                    session.shutdown().await;
                    true
                }
            }
        })
        .collect::<FuturesUnordered<_>>();
    let mut graceful = true;
    while let Some(stopped_gracefully) = pending.next().await {
        graceful &= stopped_gracefully;
    }
    graceful
}
