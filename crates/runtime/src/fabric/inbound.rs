use crate::fabric::sync::atomic::{AtomicU64, Ordering};
use crate::fabric::types::{is_resident_kind, Reject};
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

/// 关闭位与两类计数的唯一状态；不含唤醒通道，loom 模型直接驱动它。
#[derive(Default)]
pub(crate) struct InboundCore {
    state: AtomicU64,
}

impl InboundCore {
    fn try_enter(&self, unit: u64, mask: u64) -> bool {
        let mut state = self.state.load(Ordering::Acquire);
        loop {
            if state & CLOSED != 0 || state & mask == mask {
                return false;
            }
            match self.state.compare_exchange_weak(
                state,
                state + unit,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(current) => state = current,
            }
        }
    }

    fn close(&self) {
        self.state.fetch_or(CLOSED, Ordering::AcqRel);
    }

    fn is_closed(&self) -> bool {
        self.state.load(Ordering::Acquire) & CLOSED != 0
    }

    /// 归还一个单位，返回该类计数是否因此归零；归零前已接纳的工作全部做完了。
    fn leave(&self, unit: u64, mask: u64) -> bool {
        let previous = self.state.fetch_sub(unit, Ordering::AcqRel);
        debug_assert!(previous & mask > 0);
        previous & mask == unit
    }

    fn active(&self, mask: u64) -> u64 {
        self.state.load(Ordering::Acquire) & mask
    }
}

#[derive(Default)]
struct InboundState {
    core: InboundCore,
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
        self.state.core.try_enter(unit, mask).then(|| InboundLease {
            state: self.state.clone(),
            unit,
            mask,
        })
    }

    pub(crate) fn close(&self) {
        self.state.core.close();
    }

    /// `try_enter` 被拒时回给对端的原因：关闭是终局，对端要换节点而不是退避重试；满载才是背压。
    pub(crate) fn refusal(&self) -> Reject {
        if self.state.core.is_closed() {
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
            if self.state.core.active(mask) == 0 {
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
        if self.state.core.leave(self.unit, self.mask) {
            self.state.idle.notify_waiters();
        }
    }
}

#[cfg(all(test, not(kxed_loom)))]
mod tests {
    use super::*;
    use crate::fabric::{KIND_EVENT, KIND_RESIDENT_CALL, KIND_RESIDENT_RELEASE};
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

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::{InboundCore, MAILBOX_ACTIVE, MAILBOX_UNIT, RESIDENT_ACTIVE, RESIDENT_UNIT};
    use loom::sync::Arc;
    use loom::thread;

    /// 关闭与进入并发：close 返回后不会再进入，已进入的租约归还后两类计数都归零。
    #[test]
    fn close_linearizes_against_entering() {
        loom::model(|| {
            let core = Arc::new(InboundCore::default());
            let closer = {
                let core = core.clone();
                thread::spawn(move || core.close())
            };
            let enterer = {
                let core = core.clone();
                thread::spawn(move || {
                    if !core.try_enter(MAILBOX_UNIT, MAILBOX_ACTIVE) {
                        return false;
                    }
                    assert!(core.leave(MAILBOX_UNIT, MAILBOX_ACTIVE));
                    true
                })
            };
            closer.join().unwrap();
            enterer.join().unwrap();
            assert!(core.is_closed());
            assert!(!core.try_enter(MAILBOX_UNIT, MAILBOX_ACTIVE));
            assert!(!core.try_enter(RESIDENT_UNIT, RESIDENT_ACTIVE));
            assert_eq!(core.active(MAILBOX_ACTIVE | RESIDENT_ACTIVE), 0);
        });
    }

    /// 两类计数各占一侧 31 位：并发进入只加到各自的位段，互不串位也不把对方计成满载。
    #[test]
    fn classes_count_in_their_own_bit_range() {
        loom::model(|| {
            let core = Arc::new(InboundCore::default());
            let mailbox = {
                let core = core.clone();
                thread::spawn(move || {
                    let first = core.try_enter(MAILBOX_UNIT, MAILBOX_ACTIVE);
                    let second = core.try_enter(MAILBOX_UNIT, MAILBOX_ACTIVE);
                    (first, second)
                })
            };
            let resident = {
                let core = core.clone();
                thread::spawn(move || core.try_enter(RESIDENT_UNIT, RESIDENT_ACTIVE))
            };
            assert_eq!(mailbox.join().unwrap(), (true, true));
            assert!(resident.join().unwrap());
            assert_eq!(core.active(MAILBOX_ACTIVE), 2);
            assert_eq!(core.active(RESIDENT_ACTIVE), RESIDENT_UNIT);
            assert!(!core.is_closed());
        });
    }
}
