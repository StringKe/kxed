use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::watch;

/// 服务端主动结束连接时写给客户端的 close：应用经 `CloseReason` 断开，或入站消息超过上限。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Close {
    Reason(kxed_core::CloseReason),
    MessageTooBig,
}

pub(crate) struct ConnectionTermination {
    requested: AtomicBool,
    signal: watch::Sender<bool>,
    close: Mutex<Option<Close>>,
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
        self.close.lock().get_or_insert(Close::Reason(reason));
        self.request();
    }

    pub(crate) fn request_message_too_big(&self) {
        self.close.lock().get_or_insert(Close::MessageTooBig);
        self.request();
    }

    pub(crate) fn is_message_too_big(&self) -> bool {
        *self.close.lock() == Some(Close::MessageTooBig)
    }

    pub(crate) fn close_reason(&self) -> Option<kxed_core::CloseReason> {
        match *self.close.lock() {
            Some(Close::Reason(reason)) => Some(reason),
            Some(Close::MessageTooBig) | None => None,
        }
    }

    /// WebSocket close 帧的 code 与 reason；没有记下原因时为 `None`。
    pub(crate) fn close_frame(&self) -> Option<(u16, &'static str)> {
        self.close.lock().map(|close| match close {
            Close::Reason(reason) => (reason.code(), reason.reason()),
            Close::MessageTooBig => (1009, "message_too_big"),
        })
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
