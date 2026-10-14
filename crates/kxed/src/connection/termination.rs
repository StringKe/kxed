use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::watch;

pub(crate) struct ConnectionTermination {
    requested: AtomicBool,
    signal: watch::Sender<bool>,
    close: Mutex<Option<kxed_core::CloseReason>>,
}

impl ConnectionTermination {
    pub(crate) fn new() -> Arc<Self> {
        let (signal, _) = watch::channel(false);
        Arc::new(Self {
            requested: AtomicBool::new(false),
            signal,
            close: Mutex::new(None),
        })
    }

    pub(crate) fn request_with(&self, reason: kxed_core::CloseReason) {
        self.close.lock().get_or_insert(reason);
        self.request();
    }

    pub(crate) fn close_reason(&self) -> Option<kxed_core::CloseReason> {
        *self.close.lock()
    }

    pub(crate) fn is_requested(&self) -> bool {
        self.requested.load(Ordering::Acquire)
    }

    pub(crate) fn request(&self) {
        if !self.requested.swap(true, Ordering::AcqRel) {
            self.signal.send_replace(true);
        }
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<bool> {
        self.signal.subscribe()
    }
}
