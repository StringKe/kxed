use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::Notify;

const CLOSED: usize = 1usize << (usize::BITS - 1);
const ACTIVE: usize = CLOSED - 1;

#[derive(Default)]
struct InboundState {
    state: AtomicUsize,
    idle: Notify,
}

#[derive(Clone, Default)]
pub(crate) struct InboundTracker {
    state: Arc<InboundState>,
}

impl InboundTracker {
    pub(crate) fn try_enter(&self) -> Option<InboundLease> {
        let mut state = self.state.state.load(Ordering::Acquire);
        loop {
            if state & CLOSED != 0 || state & ACTIVE == ACTIVE {
                return None;
            }
            match self.state.state.compare_exchange_weak(
                state,
                state + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(InboundLease {
                        state: self.state.clone(),
                    });
                }
                Err(current) => state = current,
            }
        }
    }

    pub(crate) fn close(&self) {
        self.state.state.fetch_or(CLOSED, Ordering::AcqRel);
    }

    pub(crate) async fn wait_idle(&self) {
        loop {
            let mut notified = std::pin::pin!(self.state.idle.notified());
            let _ = notified.as_mut().enable();
            if self.state.state.load(Ordering::Acquire) & ACTIVE == 0 {
                return;
            }
            notified.await;
        }
    }
}

pub(crate) struct InboundLease {
    state: Arc<InboundState>,
}

impl Drop for InboundLease {
    fn drop(&mut self) {
        let previous = self.state.state.fetch_sub(1, Ordering::AcqRel);
        debug_assert!(previous & ACTIVE > 0);
        if previous & ACTIVE == 1 {
            self.state.idle.notify_waiters();
        }
    }
}
