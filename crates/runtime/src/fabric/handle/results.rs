use super::Inner;
use crate::fabric::session::PeerSession;
use crate::fabric::types::{AckError, AskError, NodeId, Reject, MAX_NODES};
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub(super) struct NodeTargets {
    nodes: [NodeId; MAX_NODES - 1],
    len: usize,
}

impl NodeTargets {
    pub(super) fn new() -> Self {
        Self {
            nodes: [NodeId(0); MAX_NODES - 1],
            len: 0,
        }
    }

    /// 满了就丢。调用方的候选集已被 `allowed_peers` 截到 `MAX_NODES - 1`，越界只会来自将来某个绕过截断的新调用方，那时应该少投递而不是 panic。
    pub(super) fn push(&mut self, node: NodeId) {
        if self.len >= self.nodes.len() {
            return;
        }
        self.nodes[self.len] = node;
        self.len += 1;
    }

    pub(super) fn sort(&mut self) {
        self.nodes[..self.len].sort_unstable();
    }

    pub(super) fn as_slice(&self) -> &[NodeId] {
        &self.nodes[..self.len]
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }
}

pub(super) struct SessionTarget {
    pub(super) peer: NodeId,
    pub(super) session: Result<Arc<PeerSession>, Reject>,
}

pub(super) struct SessionTargets {
    targets: [Option<SessionTarget>; MAX_NODES - 1],
    len: usize,
}

impl SessionTargets {
    pub(super) fn new() -> Self {
        Self {
            targets: std::array::from_fn(|_| None),
            len: 0,
        }
    }

    /// 与 `NodeTargets::push` 同一边界：容量来自同一个 `MAX_NODES - 1` 假设。
    pub(super) fn push(&mut self, target: SessionTarget) {
        if self.len >= self.targets.len() {
            return;
        }
        self.targets[self.len] = Some(target);
        self.len += 1;
    }

    pub(super) fn into_iter(self) -> impl Iterator<Item = SessionTarget> {
        self.targets.into_iter().take(self.len).flatten()
    }
}

#[derive(Default)]
pub(super) struct RejectSummary {
    count: usize,
    succeeded: bool,
    failure: Option<Reject>,
}

impl RejectSummary {
    pub(super) fn record(&mut self, result: Result<(), Reject>) {
        self.count += 1;
        match result {
            Ok(()) => self.succeeded = true,
            Err(error)
                if self
                    .failure
                    .is_none_or(|current| reject_priority(error) < reject_priority(current)) =>
            {
                self.failure = Some(error);
            }
            Err(_) => {}
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub(super) fn succeeded(&self) -> bool {
        self.succeeded
    }

    /// 已记录的失败里优先级最高的原因，不论是否有成功。
    pub(super) fn failure(&self) -> Option<Reject> {
        self.failure
    }

    pub(super) fn finish(self) -> Result<(), Reject> {
        self.failure
            .map_or_else(|| self.succeeded.then_some(()).ok_or(Reject::NoRoute), Err)
    }
}

#[derive(Default)]
pub(super) struct AckSummary {
    count: usize,
    succeeded: bool,
    failure: Option<AckError>,
}

impl AckSummary {
    pub(super) fn record(&mut self, result: Result<(), AckError>) {
        self.count += 1;
        match result {
            Ok(()) => self.succeeded = true,
            Err(error) => {
                let replace = self
                    .failure
                    .as_ref()
                    .is_none_or(|current| ack_priority(&error) < ack_priority(current));
                if replace {
                    self.failure = Some(error);
                }
            }
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub(super) fn succeeded(&self) -> bool {
        self.succeeded
    }

    pub(super) fn failed(&self) -> bool {
        self.failure.is_some()
    }

    pub(super) fn finish(self) -> Result<(), AckError> {
        self.failure.map_or_else(
            || self.succeeded.then_some(()).ok_or(AckError::NoRoute),
            Err,
        )
    }
}

fn reject_priority(error: Reject) -> u8 {
    match error {
        Reject::Busy => 0,
        Reject::TooLarge => 1,
        Reject::Encode => 2,
        Reject::Closed => 3,
        Reject::PeerDead => 4,
        Reject::NoRoute => 5,
        _ => 3,
    }
}

/// 多目标聚合里只要有一份帧可能已执行，整体就不能报成可安全重发的背压或未送达。
fn ack_priority(error: &AckError) -> u8 {
    match error {
        AckError::Timeout => 0,
        AckError::Interrupted => 1,
        AckError::PeerBusy => 2,
        AckError::Busy => 3,
        AckError::Overloaded => 4,
        AckError::TooLarge => 5,
        AckError::Closed => 6,
        AckError::PeerDead => 7,
        AckError::NoRoute => 8,
    }
}

pub(super) fn emergency_stop_inner(inner: &Inner) {
    inner.inbound.close();
    inner.closed.store(true, Ordering::Release);
    inner.shutdown_done.store(true, Ordering::Release);
    inner.membership_epoch_tx.lock().take();
    inner.ask_handlers.close();
    inner.local_ask_tasks.close();
    inner.close_notify.notify_waiters();

    let mut sessions: Vec<_> = inner
        .sessions
        .lock()
        .drain()
        .map(|(_, session)| session)
        .collect();
    sessions.extend(std::mem::take(&mut *inner.retired_sessions.lock()));
    for session in sessions {
        session.abort();
    }
    inner.metrics.sessions.store(0, Ordering::Relaxed);

    inner.asks.fail_all(AskError::Interrupted);
    inner.acks.fail_all(AckError::Interrupted);
    drop(std::mem::take(&mut *inner.tasks.lock()));
    if let Some(membership) = inner.membership.lock().take() {
        membership.abort();
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        emergency_stop_inner(self);
    }
}

#[cfg(test)]
mod tests {
    use super::{AckError, AckSummary};

    #[test]
    fn may_have_executed_outcome_wins_over_retryable_failures() {
        let retryable = [
            AckError::Busy,
            AckError::PeerBusy,
            AckError::Overloaded,
            AckError::TooLarge,
            AckError::Closed,
            AckError::PeerDead,
            AckError::NoRoute,
        ];
        for uncertain in [AckError::Timeout, AckError::Interrupted] {
            for other in retryable.clone() {
                let orders = [
                    [other.clone(), uncertain.clone()],
                    [uncertain.clone(), other.clone()],
                ];
                for order in orders {
                    let mut summary = AckSummary::default();
                    for error in order {
                        summary.record(Err(error));
                    }
                    let outcome = summary.finish().expect_err("全部失败");
                    assert!(
                        outcome.may_have_executed(),
                        "{uncertain:?} 与 {other:?} 聚合成了 {outcome:?}"
                    );
                }
            }
        }
    }
}
