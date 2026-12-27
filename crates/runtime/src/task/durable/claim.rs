use super::failure;
use crate::task::metrics::StorageOperation;
use crate::task::runtime::RuntimeShared;
use crate::task::storage::{ClaimedTasks, StoredTask, TaskClaim, TaskStore, TaskStoreError};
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
        let leases: Vec<_> = records
            .tasks
            .into_iter()
            .chain(records.skipped)
            .filter_map(|record| record.lease)
            .collect();
        tracing::warn!(
            elapsed_ms = started.elapsed().as_millis() as u64,
            released = leases.len(),
            "abandoned Task store claim finished; its leases are released"
        );
        super::held::release_all(&owner, &*store, leases).await;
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
            if let Err(error) = joined
                && error.is_panic() {
                    std::panic::resume_unwind(error.into_panic());
                }
        }
        () = shared.drain_started.cancelled() => {}
    }
    Err(TaskStoreError::Unavailable)
}

#[cfg(test)]
mod tests {
    use super::super::held::{
        RELEASE_CONCURRENCY,
        tests::{MockReleaseStore, test_lease, test_shared},
    };
    use super::*;
    use crate::task::TaskStatus;
    use crate::task::storage::{StoredTaskType, TaskAdmission};
    use bytes::Bytes;
    use kxed_core::audit::Actor;
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    use tokio::sync::Notify;

    fn stored_task(index: u64) -> StoredTask {
        let lease = test_lease(index);
        StoredTask {
            admission: TaskAdmission {
                id: lease.id,
                task_type: StoredTaskType {
                    kind: 100,
                    name: "claim_release_test".into(),
                    version: 1,
                },
                input: Bytes::new(),
                due_unix_ms: 0,
                scheduled: false,
                idempotency: None,
                fingerprint: [0; 32],
                actor: Actor::system(),
                priority: crate::task::TaskPriority::Normal,
                trace: None,
                exclusive: None,
                unique: None,
            },
            status: TaskStatus::Running,
            result: None,
            lease: Some(lease),
        }
    }

    fn claim_request() -> TaskClaim {
        TaskClaim {
            owner: [1; 16],
            declarations: vec![StoredTaskType {
                kind: 100,
                name: "claim_release_test".into(),
                version: 1,
            }],
            limit: 16,
            lease_for: Duration::from_secs(5),
            limits: Vec::new(),
        }
    }

    #[tokio::test]
    async fn abandoned_claim_releases_tasks_and_skipped_with_bounded_concurrency() {
        let shared = test_shared(Duration::from_millis(25));
        let entered = Arc::new(Notify::new());
        let gate = Arc::new(Notify::new());
        let tasks: Vec<_> = (0..10).map(stored_task).collect();
        let skipped: Vec<_> = (10..16).map(stored_task).collect();
        let expected: HashSet<_> = tasks
            .iter()
            .chain(skipped.iter())
            .map(|record| record.lease.unwrap().id)
            .collect();

        let mock = Arc::new(MockReleaseStore {
            claim_gate: Some(gate.clone()),
            claim_entered: Some(entered.clone()),
            claim_result: std::sync::Mutex::new(Some(Ok(ClaimedTasks {
                tasks,
                skipped,
                interrupted: None,
                contended: false,
            }))),
            ..MockReleaseStore::new(Duration::from_millis(20))
        });
        let store: Arc<dyn TaskStore> = mock.clone();
        let releases = TaskTracker::new();

        let claim_task = tokio::spawn({
            let shared = shared.clone();
            let store = store.clone();
            let releases = releases.clone();
            async move { claim(&shared, &store, claim_request(), &releases).await }
        });

        entered.notified().await;
        tokio::time::sleep(Duration::from_millis(60)).await;
        gate.notify_one();

        let result = claim_task.await.unwrap();
        assert!(matches!(result, Err(TaskStoreError::Unavailable)));

        releases.close();
        releases.wait().await;

        assert_eq!(mock.released_ids(), expected);
        let max_active = mock.max_active_releases.load(Ordering::Acquire);
        assert!(
            max_active > 1 && max_active <= RELEASE_CONCURRENCY,
            "expected bounded concurrent release in 2..={RELEASE_CONCURRENCY}, got {max_active}"
        );
    }

    #[tokio::test]
    async fn drain_aborted_claim_releases_tasks_and_skipped() {
        let shared = test_shared(Duration::from_millis(20));
        let entered = Arc::new(Notify::new());
        let gate = Arc::new(Notify::new());
        let tasks: Vec<_> = (0..3).map(stored_task).collect();
        let skipped: Vec<_> = (3..6).map(stored_task).collect();
        let expected: HashSet<_> = tasks
            .iter()
            .chain(skipped.iter())
            .map(|record| record.lease.unwrap().id)
            .collect();

        let mock = Arc::new(MockReleaseStore {
            claim_gate: Some(gate.clone()),
            claim_entered: Some(entered.clone()),
            claim_result: std::sync::Mutex::new(Some(Ok(ClaimedTasks {
                tasks,
                skipped,
                interrupted: None,
                contended: false,
            }))),
            ..MockReleaseStore::new(Duration::from_millis(5))
        });
        let store: Arc<dyn TaskStore> = mock.clone();
        let releases = TaskTracker::new();

        let claim_task = tokio::spawn({
            let shared = shared.clone();
            let store = store.clone();
            let releases = releases.clone();
            async move { claim(&shared, &store, claim_request(), &releases).await }
        });

        entered.notified().await;
        tokio::time::sleep(Duration::from_millis(40)).await;
        shared.drain_started.cancel();

        let result = claim_task.await.unwrap();
        assert!(matches!(result, Err(TaskStoreError::Unavailable)));

        gate.notify_one();
        releases.close();
        releases.wait().await;

        assert_eq!(mock.released_ids(), expected);
    }
}
