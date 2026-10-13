use super::super::{PageCell, PageState};
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};
use tokio::sync::OwnedMutexGuard;

type Waiting = Pin<Box<dyn Future<Output = OwnedMutexGuard<PageState>> + Send>>;

/// 页锁上的一个排队位。tokio 的 Mutex 按首次 poll 的先后排队，在发布方同步 poll 一次，
/// 同一 page 的消息就按 publish 的调用顺序拿到锁，与后台任务何时被调度无关。
pub(super) enum Turn {
    Held(OwnedMutexGuard<PageState>),
    Waiting(Waiting),
}

impl Turn {
    pub(super) fn queue(cell: &PageCell) -> Self {
        let mut waiting: Waiting = Box::pin(cell.shared().lock_owned());
        match waiting
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(guard) => Self::Held(guard),
            Poll::Pending => Self::Waiting(waiting),
        }
    }

    pub(super) async fn acquire(self) -> OwnedMutexGuard<PageState> {
        match self {
            Self::Held(guard) => guard,
            Self::Waiting(waiting) => waiting.await,
        }
    }
}
