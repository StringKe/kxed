use super::ExecutionLease;
use std::future::{poll_fn, Future};
use std::task::Poll;

impl ExecutionLease {
    pub async fn guard<F: Future>(&self, future: F) -> Option<F::Output> {
        tokio::pin!(future);
        // SIGSTOP 恢复后先检查租约，再 poll 业务 future，不能依赖续租任务的调度顺序。
        let guarded = poll_fn(|cx| {
            if self.is_live() {
                future.as_mut().poll(cx).map(Some)
            } else {
                self.revoke();
                Poll::Ready(None)
            }
        });
        // 挂起的业务 future 不会被 poll：续租未确认时本地租期一到就要撤销，不能等续租循环的下一次退避醒来。
        let expiry = async {
            loop {
                tokio::time::sleep_until(self.valid_until()).await;
                if !self.is_live() {
                    self.revoke();
                    return;
                }
            }
        };
        tokio::select! {
            biased;
            () = self.revoked.cancelled() => None,
            () = expiry => None,
            value = guarded => value,
        }
    }
}
