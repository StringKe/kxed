use std::future::Future;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::time::Instant;

/// 续跑的截止时刻，由最先被放弃的一层定为放弃时刻加 `grace`；嵌套的续跑共用它，放弃后合计只续跑一个 `grace`。
#[derive(Clone, Default)]
pub(in crate::task::storage::sql) struct Cutoff(Arc<OnceLock<Instant>>);

impl Cutoff {
    pub(super) fn after(&self, grace: Duration) -> Instant {
        *self.0.get_or_init(|| Instant::now() + grace)
    }
}

/// 调用方放弃后任务继续运行至 `cutoff` 截止时刻；到期后丢弃 future，未结束事务随连接归还由回池探测限时关闭并释放写闸与许可。
pub(super) async fn detached_until<T: Send + 'static>(
    work: impl Future<Output = T> + Send + 'static,
    grace: Option<Duration>,
    cutoff: Cutoff,
) -> Option<T> {
    let Some(grace) = grace else {
        return detached(work).await;
    };
    let (_caller, abandoned) = tokio::sync::oneshot::channel::<()>();
    detached(async move {
        let mut work = std::pin::pin!(work);
        tokio::select! {
            biased;
            done = &mut work => Some(done),
            _ = abandoned => tokio::time::timeout_at(cutoff.after(grace), work).await.ok(),
        }
    })
    .await
    .flatten()
}

/// 独立任务 panic 时在调用方重新抛出；runtime 关闭取消了任务时返回 `None`。
pub(super) async fn detached<T: Send + 'static>(
    work: impl Future<Output = T> + Send + 'static,
) -> Option<T> {
    match tokio::spawn(work).await {
        Ok(done) => Some(done),
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{detached_until, Cutoff};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::Semaphore;

    #[tokio::test(start_paused = true)]
    async fn a_waiting_caller_keeps_work_running_past_the_grace() {
        let work = async {
            tokio::time::sleep(Duration::from_secs(60)).await;
            7
        };
        let done = detached_until(work, Some(Duration::from_secs(5)), Cutoff::default()).await;
        assert_eq!(done, Some(7));
    }

    #[tokio::test(start_paused = true)]
    async fn abandoned_work_releases_its_permit_when_the_grace_ends() {
        let gate = Arc::new(Semaphore::new(1));
        let permit = gate.clone().acquire_owned().await.unwrap();
        let stuck = async move {
            let _permit = permit;
            std::future::pending::<()>().await
        };
        let grace = Some(Duration::from_secs(5));
        let caller = tokio::spawn(detached_until(stuck, grace, Cutoff::default()));
        tokio::time::sleep(Duration::from_secs(1)).await;
        caller.abort();
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert_eq!(gate.available_permits(), 0);
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(gate.available_permits(), 1);
    }

    /// 外层任务到达截止时刻丢弃内层时，共享同一 `Cutoff` 的内层任务同步截止，不额外延长宽限期。
    #[tokio::test(start_paused = true)]
    async fn nested_work_sharing_a_cutoff_releases_its_permit_one_grace_after_abandonment() {
        let gate = Arc::new(Semaphore::new(1));
        let permit = gate.clone().acquire_owned().await.unwrap();
        let grace = Some(Duration::from_secs(5));
        let cutoff = Cutoff::default();
        let inner = cutoff.clone();
        let outer = async move {
            let stuck = async move {
                let _permit = permit;
                std::future::pending::<()>().await
            };
            detached_until(stuck, grace, inner).await
        };
        let caller = tokio::spawn(detached_until(outer, grace, cutoff));
        tokio::time::sleep(Duration::from_secs(1)).await;
        caller.abort();
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert_eq!(gate.available_permits(), 0);
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(gate.available_permits(), 1);
    }
}
