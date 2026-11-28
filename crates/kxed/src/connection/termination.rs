use crate::sync::atomic::{AtomicBool, Ordering};
use crate::sync::Mutex;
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

    /// 只记下 close 原因、不结束连接：停机时在途 handler 还能收尾，之后无论谁结束连接都带这个原因。
    pub(crate) fn note(&self, reason: kxed_core::CloseReason) {
        self.close.lock().get_or_insert(Close::Reason(reason));
    }

    pub(crate) fn request_message_too_big(&self) {
        self.close.lock().get_or_insert(Close::MessageTooBig);
        self.request();
    }

    pub(crate) fn is_message_too_big(&self) -> bool {
        *self.close.lock() == Some(Close::MessageTooBig)
    }

    /// WebSocket close 帧的 code 与 reason；没有记下原因时为 `None`。
    pub(crate) fn close_frame(&self) -> Option<(u16, &'static str)> {
        self.close.lock().map(|close| match close {
            Close::Reason(reason) => (reason.code(), reason.reason()),
            Close::MessageTooBig => (1009, "message_too_big"),
        })
    }

    /// 记下的应用侧 close 原因；消息过大不是应用原因时是 `None`。
    #[cfg(all(test, kxed_loom))]
    pub(crate) fn close_reason(&self) -> Option<kxed_core::CloseReason> {
        self.close.lock().and_then(|close| match close {
            Close::Reason(reason) => Some(reason),
            Close::MessageTooBig => None,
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

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::ConnectionTermination;
    use kxed_core::CloseReason;
    use loom::thread;

    /// 原因先记下再置结束标志：另一个线程看到 `is_requested` 为真时，close 原因必须已经可读。
    #[test]
    fn a_reader_that_sees_the_request_also_sees_the_close_reason() {
        loom::model(|| {
            let termination = ConnectionTermination::new();
            let reader = {
                let termination = termination.clone();
                thread::spawn(move || {
                    if termination.is_requested() {
                        assert_eq!(
                            termination.close_reason(),
                            Some(CloseReason::ServiceRestart)
                        );
                    }
                })
            };
            termination.request_with(CloseReason::ServiceRestart);
            reader.join().unwrap();
            assert!(termination.is_requested());
            assert_eq!(
                termination.close_reason(),
                Some(CloseReason::ServiceRestart)
            );
        });
    }

    /// 原因 first-wins：并发的两种结束请求只有一种被记下，之后再请求另一种也改不动它，`is_message_too_big` 与 close 帧读到的是同一个变体。
    #[test]
    fn concurrent_close_requests_agree_on_a_single_variant() {
        loom::model(|| {
            let termination = ConnectionTermination::new();
            let reason = {
                let termination = termination.clone();
                thread::spawn(move || termination.request_with(CloseReason::PolicyViolation))
            };
            let too_big = {
                let termination = termination.clone();
                thread::spawn(move || termination.request_message_too_big())
            };
            reason.join().unwrap();
            too_big.join().unwrap();
            let too_big_won = termination.is_message_too_big();
            if too_big_won {
                termination.request_with(CloseReason::PolicyViolation);
            } else {
                termination.request_message_too_big();
            }
            assert_eq!(termination.is_message_too_big(), too_big_won);
            assert_eq!(
                termination.close_frame(),
                Some(if too_big_won {
                    (1009, "message_too_big")
                } else {
                    (
                        CloseReason::PolicyViolation.code(),
                        CloseReason::PolicyViolation.reason(),
                    )
                })
            );
        });
    }
}
