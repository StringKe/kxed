use std::future::Future;
use std::time::Duration;

/// sqlx 不开 TCP keepalive，黑洞连接上已被确认、回复丢失的语句会永远等下去。调用方放弃后续跑只给 `grace`，
/// 到期丢弃 future：连接带着未结束的事务回池，由自建池的归还检查限时并硬关，写闸与许可随之交还。
pub(super) async fn detached_with_grace<T: Send + 'static>(
    work: impl Future<Output = T> + Send + 'static,
    grace: Option<Duration>,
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
            _ = abandoned => tokio::time::timeout(grace, work).await.ok(),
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
    use super::detached_with_grace;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::Semaphore;

    #[tokio::test(start_paused = true)]
    async fn a_waiting_caller_keeps_work_running_past_the_grace() {
        let work = async {
            tokio::time::sleep(Duration::from_secs(60)).await;
            7
        };
        let done = detached_with_grace(work, Some(Duration::from_secs(5))).await;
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
        let caller = tokio::spawn(detached_with_grace(stuck, Some(Duration::from_secs(5))));
        tokio::time::sleep(Duration::from_secs(1)).await;
        caller.abort();
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert_eq!(gate.available_permits(), 0);
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(gate.available_permits(), 1);
    }
}
