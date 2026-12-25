use super::failure;
use crate::task::metrics::StorageOperation;
use crate::task::runtime::RuntimeShared;
use crate::task::storage::{ClaimedTasks, StoredTask, TaskClaim, TaskStore, TaskStoreError};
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

/// 互斥键已被占用的 `ExclusivePolicy::Skip` 记录直接凭本次租约结算为取消；结算未确认时交还租约，留待下次领取重判。
async fn cancel_skipped(shared: &RuntimeShared, store: &dyn TaskStore, skipped: Vec<StoredTask>) {
    for record in skipped {
        let Some(lease) = record.lease else {
            continue;
        };
        let cancelled = crate::task::entry::StoredResult {
            kind: record.admission.task_type.kind,
            version: record.admission.task_type.version,
            outcome: crate::task::entry::StoredOutcome::Cancelled,
        };
        let finished = match crate::task::codec::encode_bounded(
            &cancelled,
            crate::task::MIN_ENCODED_RESULT_BYTES,
        ) {
            Ok(wire) => {
                let retention = shared.settings.result_ttl;
                let finish =
                    store.finish(lease, crate::task::TaskStatus::Cancelled, wire, retention);
                tokio::time::timeout(shared.settings.control_timeout(), finish).await
            }
            Err(_) => Ok(Err(TaskStoreError::InvalidRecord)),
        };
        if !matches!(finished, Ok(Ok(_))) {
            failure::release(shared, store, lease).await;
        }
    }
}

/// 领取请求发出后可能在调用方超时放弃后才落库，因此在独立任务中完成并在调用方放弃时释放租约。
/// 超时后当前通道等待该任务结束以避免堆积（drain 启动后立即停止等待）；任务登记在 `releases` 中供停机关闭存储前等待交还完成。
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
                    tracing::warn!(
                        timeout_ms = shared.settings.control_timeout().as_millis() as u64,
                        "Task store claim exceeded the control timeout; its leases are released and the claim counts as Unavailable"
                    );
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
