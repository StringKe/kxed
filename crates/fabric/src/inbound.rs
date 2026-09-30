use crate::types::{is_resident_kind, Reject};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::Notify;

// 两类在途计数与关闭位打包在同一个原子量里，关闭与进入对两类是同一次 CAS，不会在两个原子量之间漏判。
const CLOSED: u64 = 1 << 63;
const CLASS_BITS: u32 = 31;
const CLASS_MAX: u64 = (1 << CLASS_BITS) - 1;
const MAILBOX_UNIT: u64 = 1;
const MAILBOX_ACTIVE: u64 = CLASS_MAX;
const RESIDENT_UNIT: u64 = 1 << CLASS_BITS;
const RESIDENT_ACTIVE: u64 = CLASS_MAX << CLASS_BITS;

#[derive(Default)]
struct InboundState {
    state: AtomicU64,
    idle: Notify,
}

#[derive(Clone, Default)]
pub(crate) struct InboundTracker {
    state: Arc<InboundState>,
}

impl InboundTracker {
    pub(crate) fn try_enter(&self, kind: u16) -> Option<InboundLease> {
        let (unit, mask) = if is_resident_kind(kind) {
            (RESIDENT_UNIT, RESIDENT_ACTIVE)
        } else {
            (MAILBOX_UNIT, MAILBOX_ACTIVE)
        };
        let mut state = self.state.state.load(Ordering::Acquire);
        loop {
            if state & CLOSED != 0 || state & mask == mask {
                return None;
            }
            match self.state.state.compare_exchange_weak(
                state,
                state + unit,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(InboundLease {
                        state: self.state.clone(),
                        unit,
                        mask,
                    });
                }
                Err(current) => state = current,
            }
        }
    }

    pub(crate) fn close(&self) {
        self.state.state.fetch_or(CLOSED, Ordering::AcqRel);
    }

    /// `try_enter` 被拒时回给对端的原因：关闭是终局，对端要换节点而不是退避重试；满载才是背压。
    pub(crate) fn refusal(&self) -> Reject {
        if self.state.state.load(Ordering::Acquire) & CLOSED != 0 {
            Reject::Closed
        } else {
            Reject::Busy
        }
    }

    pub(crate) async fn wait_idle(&self) {
        self.wait_until_clear(MAILBOX_ACTIVE | RESIDENT_ACTIVE)
            .await;
    }

    pub(crate) async fn wait_mailbox_idle(&self) {
        self.wait_until_clear(MAILBOX_ACTIVE).await;
    }

    async fn wait_until_clear(&self, mask: u64) {
        loop {
            let mut notified = std::pin::pin!(self.state.idle.notified());
            let _ = notified.as_mut().enable();
            if self.state.state.load(Ordering::Acquire) & mask == 0 {
                return;
            }
            notified.await;
        }
    }
}

pub(crate) struct InboundLease {
    state: Arc<InboundState>,
    unit: u64,
    mask: u64,
}

impl Drop for InboundLease {
    fn drop(&mut self) {
        let previous = self.state.state.fetch_sub(self.unit, Ordering::AcqRel);
        debug_assert!(previous & self.mask > 0);
        if previous & self.mask == self.unit {
            self.state.idle.notify_waiters();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{KIND_EVENT, KIND_RESIDENT_CALL, KIND_RESIDENT_RELEASE};
    use std::time::Duration;

    async fn settles(wait: impl std::future::Future<Output = ()>) -> bool {
        tokio::time::timeout(Duration::from_millis(50), wait)
            .await
            .is_ok()
    }

    #[tokio::test]
    async fn mailbox_idle_ignores_resident_work_while_full_idle_waits_for_it() {
        let tracker = InboundTracker::default();
        let call = tracker.try_enter(KIND_RESIDENT_CALL).unwrap();
        let release = tracker.try_enter(KIND_RESIDENT_RELEASE).unwrap();
        let event = tracker.try_enter(KIND_EVENT).unwrap();
        assert!(!settles(tracker.wait_mailbox_idle()).await);
        drop(event);
        assert!(settles(tracker.wait_mailbox_idle()).await);
        assert!(!settles(tracker.wait_idle()).await);
        drop(call);
        let waiter = tokio::spawn({
            let tracker = tracker.clone();
            async move { tracker.wait_idle().await }
        });
        tokio::task::yield_now().await;
        drop(release);
        assert!(settles(async { waiter.await.unwrap() }).await);
    }

    #[test]
    fn close_refuses_both_classes() {
        let tracker = InboundTracker::default();
        assert_eq!(tracker.refusal(), Reject::Busy);
        tracker.close();
        assert!(tracker.try_enter(KIND_RESIDENT_CALL).is_none());
        assert!(tracker.try_enter(KIND_EVENT).is_none());
        assert_eq!(tracker.refusal(), Reject::Closed);
    }
}
