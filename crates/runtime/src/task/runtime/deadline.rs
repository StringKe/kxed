use std::future::{Future, poll_fn};
use std::task::Poll;
use std::time::Duration;
use tokio::time::Instant;

pub(crate) struct DeadlineElapsed;

pub(crate) const RESULT_POLL_LIMIT: usize = 8;

pub(crate) fn deadline_after(duration: Duration) -> Instant {
    Instant::now().checked_add(duration).unwrap_or_else(|| {
        // 与 Tokio duration timer 共用溢出语义，避免大退出窗口跳过实际清理。
        tokio::time::sleep(duration).deadline()
    })
}

pub(crate) fn run_before_deadline<F: Future>(
    deadline: Option<Instant>,
    future: F,
) -> impl Future<Output = Result<F::Output, DeadlineElapsed>> {
    let mut future = Box::pin(future);
    async move {
        let Some(deadline) = deadline else {
            return Ok(future.await);
        };
        let guarded = poll_fn(|context| {
            // timeout 允许已过期但立即完成的 future；执行和准入都必须在每次 poll 前拒绝过期。
            if Instant::now() >= deadline {
                return Poll::Ready(Err(DeadlineElapsed));
            }
            future.as_mut().poll(context).map(Ok)
        });
        tokio::time::timeout_at(deadline, guarded)
            .await
            .unwrap_or(Err(DeadlineElapsed))
    }
}
