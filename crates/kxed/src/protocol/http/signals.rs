use futures_util::task::AtomicWaker;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use tokio_util::sync::{CancellationToken, WaitForCancellationFuture};

pub(super) enum Signal {
    Cancel,
    Closing,
}

/// 连接的取消与收口信号。连接 task 每次被 IO 唤醒都会走一遍 select，而 `CancellationToken`
/// 的每次 poll 都要加锁；这里让两个信号挂在自己的 waker 上，只有它们真的被唤醒时才重新 poll。
pub(super) struct Signals<'a> {
    cancel: Pin<Box<WaitForCancellationFuture<'a>>>,
    closing: Pin<Box<WaitForCancellationFuture<'a>>>,
    side: Arc<SideWake>,
    waker: Waker,
}

struct SideWake {
    fired: AtomicBool,
    task: AtomicWaker,
}

impl Wake for SideWake {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.fired.store(true, Ordering::Release);
        self.task.wake();
    }
}

impl<'a> Signals<'a> {
    pub(super) fn new(cancel: &'a CancellationToken, closing: &'a CancellationToken) -> Self {
        let side = Arc::new(SideWake {
            fired: AtomicBool::new(true),
            task: AtomicWaker::new(),
        });
        Self {
            cancel: Box::pin(cancel.cancelled()),
            closing: Box::pin(closing.cancelled()),
            waker: Waker::from(side.clone()),
            side,
        }
    }

    /// 已经进入收口时只等取消。
    pub(super) fn poll(&mut self, context: &mut Context<'_>, closing: bool) -> Poll<Signal> {
        self.side.task.register(context.waker());
        if !self.side.fired.swap(false, Ordering::AcqRel) {
            return Poll::Pending;
        }
        let mut own = Context::from_waker(&self.waker);
        if self.cancel.as_mut().poll(&mut own).is_ready() {
            return Poll::Ready(Signal::Cancel);
        }
        if !closing && self.closing.as_mut().poll(&mut own).is_ready() {
            return Poll::Ready(Signal::Closing);
        }
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poll(signals: &mut Signals<'_>, closing: bool) -> Option<&'static str> {
        let mut context = Context::from_waker(Waker::noop());
        match signals.poll(&mut context, closing) {
            Poll::Ready(Signal::Cancel) => Some("cancel"),
            Poll::Ready(Signal::Closing) => Some("closing"),
            Poll::Pending => None,
        }
    }

    #[test]
    fn signals_fire_once_their_token_is_cancelled_and_cancel_wins() {
        let cancel = CancellationToken::new();
        let closing = CancellationToken::new();
        let mut signals = Signals::new(&cancel, &closing);
        assert_eq!(poll(&mut signals, false), None);
        assert_eq!(poll(&mut signals, false), None);

        closing.cancel();
        assert_eq!(poll(&mut signals, false), Some("closing"));
        assert_eq!(poll(&mut signals, true), None);

        cancel.cancel();
        assert_eq!(poll(&mut signals, true), Some("cancel"));
    }

    #[test]
    fn a_token_cancelled_before_the_first_poll_is_seen() {
        let cancel = CancellationToken::new();
        let closing = CancellationToken::new();
        cancel.cancel();
        closing.cancel();
        let mut signals = Signals::new(&cancel, &closing);
        assert_eq!(poll(&mut signals, false), Some("cancel"));
    }
}
