use std::fmt::{Debug, Formatter};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::Notify;

#[derive(Default)]
struct CancellationSignal {
    cancelled: AtomicBool,
    notify: Notify,
}

impl CancellationSignal {
    fn cancel(&self) {
        if !self.cancelled.swap(true, Ordering::AcqRel) {
            self.notify.notify_waiters();
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    async fn cancelled(&self) {
        loop {
            let notified = self.notify.notified();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

#[derive(Clone, Default)]
pub struct CancellationToken {
    signal: Arc<CancellationSignal>,
}

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.signal.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.signal.is_cancelled()
    }

    pub async fn cancelled(&self) {
        self.signal.cancelled().await;
    }
}

impl Debug for CancellationToken {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CancellationToken")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

impl PartialEq for CancellationToken {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.signal, &other.signal)
    }
}

impl Eq for CancellationToken {}

pub(crate) struct Cancellation {
    local: CancellationToken,
    linked: Option<CancellationToken>,
}

impl Cancellation {
    pub fn new(linked: Option<CancellationToken>) -> Self {
        Self {
            local: CancellationToken::new(),
            linked,
        }
    }

    pub fn cancel(&self) {
        self.local.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.local.is_cancelled()
            || self
                .linked
                .as_ref()
                .is_some_and(CancellationToken::is_cancelled)
    }

    pub async fn cancelled(&self) {
        if let Some(linked) = &self.linked {
            tokio::select! {
                _ = self.local.cancelled() => {},
                _ = linked.cancelled() => {},
            }
        } else {
            self.local.cancelled().await;
        }
    }

    pub fn linked(&self) -> Option<CancellationToken> {
        self.linked.clone()
    }
}

impl Default for Cancellation {
    fn default() -> Self {
        Self::new(None)
    }
}
