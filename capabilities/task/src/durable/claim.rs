use super::job;
use crate::runtime::{InflightGuard, RuntimeShared};
use crate::storage::{StoredTask, TaskClaim, TaskStore, TaskStoreError};
use futures_util::future::join_all;
use std::sync::Arc;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

type Claimed = Result<Vec<StoredTask>, TaskStoreError>;

/// 领取发出后可能在调用方放弃之后才生效：SQLite group commit 与 Redis 脚本照常执行，SQL 的 COMMIT 可能已送达。
/// 领取在独立 task 中完成；调用方超时或被丢弃而收不到结果时由该 task 释放租约，否则这些 Task 要等整段租期。
/// 超时后仍等该 task 结束，lane 不堆积领取；该 task 最多等一个租期，连接黑洞时之后提交的租约也已临近到期。
pub(super) async fn claim(
    shared: &Arc<RuntimeShared>,
    store: &Arc<dyn TaskStore>,
    request: TaskClaim,
) -> Claimed {
    let (reply, mut outcome) = oneshot::channel::<Claimed>();
    let inflight = InflightGuard::new(shared.inflight.clone(), shared.idle.clone());
    let owner = shared.clone();
    let store = store.clone();
    let task = tokio::spawn(async move {
        let _inflight = inflight;
        let bound = request.lease_for;
        let claimed = tokio::time::timeout(bound, store.claim(request))
            .await
            .unwrap_or(Err(TaskStoreError::Unavailable));
        let Err(Ok(records)) = reply.send(claimed) else {
            return;
        };
        join_all(
            records
                .into_iter()
                .filter_map(|record| record.lease)
                .map(|lease| job::release(&owner, &*store, lease)),
        )
        .await;
    });
    match tokio::time::timeout(shared.settings.control_deadline, &mut outcome).await {
        Ok(Ok(claimed)) => claimed,
        Ok(Err(_)) => abandoned(task).await,
        Err(_) => {
            outcome.close();
            match outcome.try_recv() {
                Ok(claimed) => claimed,
                Err(_) => abandoned(task).await,
            }
        }
    }
}

async fn abandoned(task: JoinHandle<()>) -> Claimed {
    match task.await {
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        _ => Err(TaskStoreError::Unavailable),
    }
}
