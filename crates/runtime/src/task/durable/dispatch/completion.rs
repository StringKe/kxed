use super::{Completed, Dispatcher};
use crate::task::TaskFuture;
use crate::task::durable::held::Held;
use crate::task::durable::job;
use crate::task::metrics::StorageOperation;
use crate::task::storage::{StoredTask, TaskLease, TaskStoreError};
use kxed_core::{CallFailure, FailureClass};
use std::sync::atomic::Ordering;
use tokio::time::Instant;

impl Dispatcher {
    pub(super) fn claimed(
        &mut self,
        index: usize,
        limit: usize,
        mut memory: Vec<crate::task::capacity::ByteLease>,
        result: Result<(Vec<StoredTask>, bool), TaskStoreError>,
        started: Instant,
        stopping: bool,
    ) -> Result<(), TaskStoreError> {
        self.lanes[index].claiming = false;
        let graph = self.lanes[index].graph;
        let mut records = match result {
            // drain 或任务预排空前发出的领取照样交还：图 root 不经 external gate，否则会在排空中启动 mapper 或 reducer。
            Ok((records, _))
                if stopping
                    || !self.shared.external_open.load(Ordering::Acquire)
                    || self.shared.is_task_draining() =>
            {
                self.pending.push(release_claimed(&mut self.held, records));
                return Ok(());
            }
            // 触发这次领取的提示已被消费，被锁跳过的任务不能等到下一次轮询。
            Ok((records, contended)) => {
                if contended {
                    let lane = &mut self.lanes[index];
                    lane.next_claim = lane
                        .next_claim
                        .min(Instant::now() + self.shared.settings.storage_retry_backoff());
                }
                records
            }
            Err(error) => {
                self.shared
                    .metrics
                    .record_storage_error(StorageOperation::Claim);
                if !error.is_transient() {
                    tracing::error!(%error, graph, "durable Task claim failed on a non-transient storage error; the dispatcher stops");
                    return Err(error);
                }
                tracing::warn!(%error, graph, "durable Task claim failed; this lane retries after the storage backoff");
                let lane = &mut self.lanes[index];
                lane.next_claim = lane
                    .next_claim
                    .min(Instant::now() + self.shared.settings.storage_retry_backoff());
                return Ok(());
            }
        };
        // 第三方 store 多给的行没有执行槽与图内存额度，立即释放租约交还其他进程。
        if records.len() > limit {
            let excess = records.split_off(limit);
            self.shared
                .metrics
                .record_storage_error(StorageOperation::Claim);
            tracing::error!(
                limit,
                returned = limit + excess.len(),
                "Task store claim returned more records than the requested limit; the excess leases are released"
            );
            self.pending.push(release_claimed(&mut self.held, excess));
        }
        // 图配额和跨进程竞争允许部分领取，空闲执行槽仍需立即补满。
        if !records.is_empty() {
            self.lanes[index].next_claim = Instant::now();
        }
        // 满批说明积压可能还没领完：接纳提示接力给其他进程，本机已立即再领，不唤醒自己。
        if records.len() == limit {
            self.signals.relay(self.lanes[index].signal());
        }
        for record in records {
            let (id, lease) = (record.admission.id, record.lease);
            #[cfg(feature = "testing")]
            crate::task::testing::claimed(id);
            self.held.hold(lease);
            let task = job::run(
                self.shared.clone(),
                self.registry.clone(),
                self.store.clone(),
                self.signals.clone(),
                record,
                started,
                memory.pop(),
            );
            self.pending.push(Box::pin(async move {
                Completed::Settled {
                    id,
                    lane: index,
                    lease,
                    result: task.await,
                }
            }));
            self.lanes[index].active += 1;
        }
        Ok(())
    }

    pub(super) fn settled(
        &mut self,
        id: crate::task::TaskId,
        index: usize,
        lease: Option<TaskLease>,
        result: Result<job::Ran, TaskStoreError>,
        stopping: bool,
    ) {
        self.held.forget(lease);
        let backoff = self.shared.settings.storage_retry_backoff();
        let lane = &mut self.lanes[index];
        lane.active -= 1;
        lane.next_claim = Instant::now();
        match result {
            Ok(job::Ran::Settled) => self.signals.settled(id),
            Ok(job::Ran::Released) => {}
            // drain 或停机关闭了本机准入：记录已交还，属于正常摘流，不计拒绝也不退避。
            Ok(job::Ran::Rejected(
                crate::task::TaskSubmitError::Closed
                | crate::task::TaskSubmitError::AdmissionTimeout,
            )) if stopping
                || !self.shared.external_open.load(Ordering::Acquire)
                || self.shared.is_task_draining() => {}
            // 记录已交还而任务没有结束：不发完成提示，这条 lane 按存储退避，免得立即重领又在准入上等满时限。
            Ok(job::Ran::Rejected(error)) => {
                lane.back_off(backoff);
                self.shared.metrics.record_reject(&error);
                self.rejections.warn(id, error);
            }
            // 检查点在整段租期内只得到瞬时失败，记录已释放：立即重领只会再次失败，这条 lane 按存储退避。
            Err(error) if error.class() == FailureClass::NotExecuted => {
                lane.back_off(backoff);
                tracing::warn!(task_id = %id, "durable Task checkpoint stayed unavailable for its lease; the record is released and this lane backs off");
            }
            // 非暂时错误只属于这条记录：租约留到期满作为退避，其他进程之后再试，本机继续领取。
            Err(error) => {
                self.shared
                    .metrics
                    .record_storage_error(StorageOperation::Record);
                tracing::error!(task_id = %id, %error, "durable Task execution stopped; its lease is held until expiry");
            }
        }
    }
}

/// 准入拒绝在本机容量长期不足时每个退避间隔出现一次，warn 每 30 秒至多一条，其余计入下一条的 `suppressed`。
#[derive(Default)]
pub(super) struct Rejections {
    next: Option<Instant>,
    suppressed: u64,
}

impl Rejections {
    fn warn(&mut self, id: crate::task::TaskId, error: crate::task::TaskSubmitError) {
        let now = Instant::now();
        if self.next.is_some_and(|next| now < next) {
            self.suppressed += 1;
            return;
        }
        let suppressed = std::mem::take(&mut self.suppressed);
        self.next = Some(now + std::time::Duration::from_secs(30));
        tracing::warn!(task_id = %id, %error, suppressed, "claimed durable Task was not admitted locally; the record is released and this lane backs off");
    }
}

fn release_claimed(held: &mut Held, records: Vec<StoredTask>) -> TaskFuture<'static, Completed> {
    let release = held.release_later(
        records
            .into_iter()
            .filter_map(|record| record.lease)
            .collect(),
    );
    Box::pin(async move { Completed::Released(release.await) })
}
