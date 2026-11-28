use super::counters::{take, ClaimInFlight};
use super::FaultStore;
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{
    ClaimedTasks, DeadLetterScan, DeadLetterStore, Inspection, NameCount, StatusCount,
    StoredDeadLetter, StoredTask, TaskAdmission, TaskCheckpoint, TaskClaim, TaskLease, TaskStore,
    TaskStoreError,
};
use kxed_runtime::task::{TaskFuture, TaskId, TaskStatus};
use std::sync::atomic::Ordering;
use std::time::Duration;

impl TaskStore for FaultStore {
    fn admit(&self, task: TaskAdmission) -> TaskFuture<'_, Result<TaskId, TaskStoreError>> {
        Box::pin(async move {
            if self.drop_admission.swap(false, Ordering::AcqRel) {
                return Err(TaskStoreError::CommitUnknown(task.id));
            }
            let id = self.inner.admit(task).await?;
            *self.admitted.lock().unwrap() = Some(id);
            if self.hold_admission_reply.load(Ordering::Acquire) {
                std::future::pending::<()>().await;
            }
            if self.lose_admission_reply.swap(false, Ordering::AcqRel) {
                return Err(TaskStoreError::CommitUnknown(id));
            }
            Ok(id)
        })
    }

    fn get(&self, id: TaskId) -> TaskFuture<'_, Result<Option<StoredTask>, TaskStoreError>> {
        self.inner.get(id)
    }
    fn inspect(&self, id: TaskId) -> TaskFuture<'_, Result<Inspection, TaskStoreError>> {
        *self.inspections.lock().unwrap().entry(id).or_default() += 1;
        self.inner.inspect(id)
    }
    fn observe_lease(
        &self,
        lease: TaskLease,
    ) -> TaskFuture<
        '_,
        Result<Option<kxed_runtime::task::storage::TaskLeaseSnapshot>, TaskStoreError>,
    > {
        self.observations.fetch_add(1, Ordering::AcqRel);
        if take(&self.fail_observations) {
            return Box::pin(async { Err(TaskStoreError::Unavailable) });
        }
        if self.corrupt_observations.load(Ordering::Acquire) {
            return Box::pin(async { Err(TaskStoreError::CorruptRecord) });
        }
        self.inner.observe_lease(lease)
    }
    fn claim(&self, request: TaskClaim) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>> {
        let claimed = self.claim_rounds(request);
        Box::pin(async move { claimed.await.map(|claimed| claimed.tasks) })
    }
    /// 转发内层的 `claim_rounds`，持锁跳过的标志才能传到 dispatcher。
    fn claim_rounds(
        &self,
        mut request: TaskClaim,
    ) -> TaskFuture<'_, Result<ClaimedTasks, TaskStoreError>> {
        request.limit = request.limit.min(self.claim_limit.load(Ordering::Acquire))
            + self.claim_overshoot.load(Ordering::Acquire);
        Box::pin(async move {
            if self.corrupt_claim.load(Ordering::Acquire) {
                return Err(TaskStoreError::CorruptRecord);
            }
            assert!(
                !self.panic_claim.load(Ordering::Acquire),
                "injected claim panic"
            );
            if take(&self.fail_claims) {
                return Err(TaskStoreError::Unavailable);
            }
            let in_flight = self.claims_in_flight.fetch_add(1, Ordering::AcqRel) + 1;
            self.max_claims_in_flight
                .fetch_max(in_flight, Ordering::AcqRel);
            let counted = ClaimInFlight(&self.claims_in_flight);
            let slow = self.slow_claim_ms.load(Ordering::Acquire);
            tokio::time::sleep(Duration::from_millis(slow)).await;
            let claimed = self.inner.claim_rounds(request).await;
            drop(counted);
            let mut claimed = claimed?;
            if !claimed.tasks.is_empty() && self.contend_next_claim.swap(false, Ordering::AcqRel) {
                for task in std::mem::take(&mut claimed.tasks) {
                    let lease = task.lease.expect("a claimed record carries its lease");
                    self.inner.release(lease).await?;
                }
                claimed.contended = true;
            }
            let records = &claimed.tasks;
            self.claimed.fetch_add(records.len(), Ordering::AcqRel);
            if !records.is_empty() {
                self.claimed_at
                    .lock()
                    .unwrap()
                    .push(tokio::time::Instant::now());
                let delay = self.delay_claim_reply_ms.swap(0, Ordering::AcqRel);
                tokio::time::sleep(Duration::from_millis(delay)).await;
                while self.hold_claim_reply.load(Ordering::Acquire) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
            // 领到部分租约后的续领失败：已领到的照常返回，并带出打断它的错误。
            if !claimed.tasks.is_empty() && self.interrupt_claims.swap(false, Ordering::AcqRel) {
                claimed.interrupted = Some(TaskStoreError::Unavailable);
            }
            Ok(claimed)
        })
    }
    fn renew(
        &self,
        lease: TaskLease,
        duration: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        if take(&self.fail_renewals) {
            return Box::pin(async { Err(TaskStoreError::Unavailable) });
        }
        Box::pin(async move {
            let renewed = self.inner.renew(lease, duration).await?;
            if renewed {
                self.confirmed_renewals.fetch_add(1, Ordering::AcqRel);
            }
            Ok(renewed)
        })
    }
    fn checkpoint(
        &self,
        lease: TaskLease,
        checkpoint: TaskCheckpoint,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        if take(&self.fail_checkpoints) {
            return Box::pin(async { Err(TaskStoreError::Unavailable) });
        }
        // 第一个租约的 begin 照常提交，但每次确认都丢失，直到本机放弃；其余检查点与后续租约不受影响。
        if self.lose_first_begin_replies.load(Ordering::Acquire)
            && checkpoint.status == TaskStatus::Running
            && *self.first_begin_lease.lock().unwrap().get_or_insert(lease) == lease
        {
            return Box::pin(async move {
                self.inner.checkpoint(lease, checkpoint).await?;
                Err(TaskStoreError::CommitUnknown(lease.id))
            });
        }
        // 指定状态的检查点已提交而答复一直不回：停机只能丢弃仍在等待的写入。
        if *self.hold_reply.lock().unwrap() == Some(checkpoint.status) {
            return Box::pin(async move {
                self.inner.checkpoint(lease, checkpoint).await?;
                *self.first_begin_lease.lock().unwrap() = Some(lease);
                std::future::pending().await
            });
        }
        self.inner.checkpoint(lease, checkpoint)
    }

    fn finish(
        &self,
        lease: TaskLease,
        status: TaskStatus,
        result: Bytes,
        retention: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            self.finish_calls.fetch_add(1, Ordering::AcqRel);
            if self.corrupt_finish.load(Ordering::Acquire) {
                return Err(TaskStoreError::CorruptRecord);
            }
            if self.block_finish.load(Ordering::Acquire) {
                std::future::pending::<()>().await;
            }
            if take(&self.fail_finishes) {
                return Err(TaskStoreError::Unavailable);
            }
            let race = self.finish_race.lock().unwrap().take();
            if let Some(race) = race {
                race(lease, status, result.clone()).await;
                return Err(TaskStoreError::CommitUnknown(lease.id));
            }
            let won = self.inner.finish(lease, status, result, retention).await?;
            if take(&self.lose_finish_replies) {
                return Err(TaskStoreError::CommitUnknown(lease.id));
            }
            Ok(won)
        })
    }

    fn cancel(
        &self,
        id: TaskId,
        result: Bytes,
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<Option<TaskStatus>, TaskStoreError>> {
        Box::pin(async move {
            self.cancel_calls.fetch_add(1, Ordering::AcqRel);
            if self.block_cancel.load(Ordering::Acquire) {
                return Err(TaskStoreError::Unavailable);
            }
            if self.corrupt_cancel.load(Ordering::Acquire) {
                return Err(TaskStoreError::CorruptRecord);
            }
            let status = self.inner.cancel(id, result, retention, actor).await?;
            if self.lose_cancel_reply.swap(false, Ordering::AcqRel) {
                return Err(TaskStoreError::CommitUnknown(id));
            }
            Ok(status)
        })
    }
    fn release(&self, lease: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            let in_flight = self.releases_in_flight.fetch_add(1, Ordering::AcqRel) + 1;
            self.max_releases_in_flight
                .fetch_max(in_flight, Ordering::AcqRel);
            let counted = ClaimInFlight(&self.releases_in_flight);
            let slow = self.slow_release_ms.load(Ordering::Acquire);
            tokio::time::sleep(Duration::from_millis(slow)).await;
            drop(counted);
            self.inner.release(lease).await
        })
    }
    fn prune(&self, limit: usize, grace: Duration) -> TaskFuture<'_, Result<u64, TaskStoreError>> {
        if take(&self.fail_prunes) {
            return Box::pin(async { Err(TaskStoreError::Unavailable) });
        }
        self.inner.prune(limit, grace)
    }
    fn health(&self) -> TaskFuture<'_, Result<(), TaskStoreError>> {
        self.inner.health()
    }
    fn hold_unexplained(
        &self,
        lease: TaskLease,
    ) -> TaskFuture<'_, Result<Option<u32>, TaskStoreError>> {
        self.inner.hold_unexplained(lease)
    }
    /// 注入的偏移叠加在真实存储时钟上，模拟数据库主机的时钟被调整。
    fn clock(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>> {
        Box::pin(async move {
            let offset = self.clock_offset_ms.load(Ordering::Acquire);
            Ok(self.inner.clock().await? + offset)
        })
    }
    fn name_census(&self) -> TaskFuture<'_, Result<Vec<NameCount>, TaskStoreError>> {
        self.inner.name_census()
    }
    fn status_census(&self) -> TaskFuture<'_, Result<Vec<StatusCount>, TaskStoreError>> {
        self.inner.status_census()
    }
}

impl DeadLetterStore for FaultStore {
    fn list_dead(
        &self,
        scan: DeadLetterScan,
    ) -> TaskFuture<'_, Result<Vec<StoredDeadLetter>, TaskStoreError>> {
        self.inner.list_dead(scan)
    }
    fn requeue_dead(
        &self,
        id: TaskId,
        replacement: TaskAdmission,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        if !take(&self.requeues_before_failure) {
            return Box::pin(async { Err(TaskStoreError::Unavailable) });
        }
        self.inner.requeue_dead(id, replacement)
    }
    fn purge_dead(
        &self,
        ids: Vec<TaskId>,
        actor: Actor,
    ) -> TaskFuture<'_, Result<u64, TaskStoreError>> {
        self.inner.purge_dead(ids, actor)
    }
}
