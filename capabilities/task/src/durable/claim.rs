use super::failure;
use crate::metrics::StorageOperation;
use crate::runtime::RuntimeShared;
use crate::storage::{ClaimedTasks, StoredTask, TaskClaim, TaskStore, TaskStoreError};
use futures_util::future::join_all;
use std::sync::Arc;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_util::task::TaskTracker;

type Claimed = Result<ClaimedTasks, TaskStoreError>;

/// 返回领到的记录，以及是否有任务因持锁被跳过、需要按存储退避重领。
pub(super) async fn claim(
    shared: &Arc<RuntimeShared>,
    store: &Arc<dyn TaskStore>,
    request: TaskClaim,
    releases: &TaskTracker,
) -> Result<(Vec<StoredTask>, bool), TaskStoreError> {
    let claimed = claim_rounds(shared, store, request, releases).await?;
    // 部分领取照常交给 dispatcher 执行，被打断的后续轮单独计数，否则存储故障在指标上不可见。
    if let Some(error) = claimed.interrupted {
        shared.metrics.record_storage_error(StorageOperation::Claim);
        tracing::warn!(%error, claimed = claimed.tasks.len(), "Task store claim returned a partial batch after a later round failed");
    }
    cancel_skipped(shared, &**store, claimed.skipped).await;
    Ok((claimed.tasks, claimed.contended))
}

/// 互斥键被占用的 `ExclusivePolicy::Skip` 记录：持本次领取的租约直接结算为取消，handler 不运行。
/// 结算没有确认时交还租约，下一次领取重新判定。
async fn cancel_skipped(shared: &RuntimeShared, store: &dyn TaskStore, skipped: Vec<StoredTask>) {
    for record in skipped {
        let Some(lease) = record.lease else {
            continue;
        };
        let cancelled = crate::entry::StoredResult {
            kind: record.admission.task_type.kind,
            version: record.admission.task_type.version,
            outcome: crate::entry::StoredOutcome::Cancelled,
        };
        let finished =
            match crate::codec::encode_bounded(&cancelled, crate::MIN_ENCODED_RESULT_BYTES) {
                Ok(wire) => {
                    let retention = shared.settings.result_ttl;
                    let finish = store.finish(lease, crate::TaskStatus::Cancelled, wire, retention);
                    tokio::time::timeout(shared.settings.control_timeout(), finish).await
                }
                Err(_) => Ok(Err(TaskStoreError::InvalidRecord)),
            };
        if !matches!(finished, Ok(Ok(_))) {
            failure::release(shared, store, lease).await;
        }
    }
}

/// 领取发出后可能在调用方放弃之后才生效：SQLite group commit 与 Redis 脚本照常执行，SQL 的 COMMIT 可能已送达。
/// 领取在独立 task 中完成；调用方超时或被丢弃而收不到结果时由该 task 释放租约，否则这些 Task 要等整段租期。
/// 超时后 lane 仍等该 task 结束以免堆积领取，drain 开始后不再等；该 task 最多等一个租期，停机时随 `lease_stop` 放弃，登记在 releases 里让停机在关闭存储前等它交还租约。
async fn claim_rounds(
    shared: &Arc<RuntimeShared>,
    store: &Arc<dyn TaskStore>,
    request: TaskClaim,
    releases: &TaskTracker,
) -> Claimed {
    let (mut reply, mut outcome) = oneshot::channel::<Claimed>();
    let owner = shared.clone();
    let store = store.clone();
    let task = releases.spawn(async move {
        let bound = request.lease_for;
        let started = tokio::time::Instant::now();
        let claim = tokio::time::timeout(bound, store.claim_rounds(request));
        // 只有调用方已放弃时才随停机丢弃领取；仍在等结果的领取完成后照常交给 dispatcher 释放。
        let stopped = async {
            reply.closed().await;
            owner.lease_stop.cancelled().await;
        };
        let claimed = tokio::select! {
            claimed = claim => claimed.unwrap_or(Err(TaskStoreError::Unavailable)),
            () = stopped => return,
        };
        let Err(Ok(records)) = reply.send(claimed) else {
            return;
        };
        tracing::warn!(
            elapsed_ms = started.elapsed().as_millis() as u64,
            released = records.tasks.len(),
            "abandoned Task store claim finished; its leases are released"
        );
        join_all(
            records
                .tasks
                .into_iter()
                .filter_map(|record| record.lease)
                .map(|lease| failure::release(&owner, &*store, lease)),
        )
        .await;
    });
    match tokio::time::timeout(shared.settings.control_timeout(), &mut outcome).await {
        Ok(Ok(claimed)) => claimed,
        Ok(Err(_)) => abandoned(shared, task).await,
        Err(_) => {
            outcome.close();
            match outcome.try_recv() {
                Ok(claimed) => claimed,
                Err(_) => {
                    tracing::warn!(timeout_ms = shared.settings.control_timeout().as_millis() as u64, "Task store claim exceeded the control deadline; its leases are released and the claim counts as Unavailable");
                    abandoned(shared, task).await
                }
            }
        }
    }
}

async fn abandoned(shared: &RuntimeShared, task: JoinHandle<()>) -> Claimed {
    tokio::select! {
        joined = task => {
            if let Err(error) = joined {
                if error.is_panic() {
                    std::panic::resume_unwind(error.into_panic());
                }
            }
        }
        () = shared.drain_started.cancelled() => {}
    }
    Err(TaskStoreError::Unavailable)
}
