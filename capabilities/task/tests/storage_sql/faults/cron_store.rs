use super::FaultStore;
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_task::storage::{
    CronAdmission, CronAdvance, CronDue, CronOccurrenceQuery, CronScan, CronStore,
    StoredCronOccurrence, StoredCronSchedule, TaskStore, TaskStoreError,
};
use kxed_task::{CronScheduleId, TaskFuture};
use std::sync::atomic::Ordering;
use std::time::Duration;

impl CronStore for FaultStore {
    fn clock_unix_millis(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>> {
        if self.fail_cron_clock.swap(false, Ordering::AcqRel) {
            return Box::pin(async { Err(TaskStoreError::Unavailable) });
        }
        self.inner.clock_unix_millis()
    }
    fn register_cron(
        &self,
        schedule: CronAdmission,
    ) -> TaskFuture<'_, Result<StoredCronSchedule, TaskStoreError>> {
        Box::pin(async move {
            if self.fail_cron_registration.swap(false, Ordering::AcqRel) {
                return Err(TaskStoreError::Unavailable);
            }
            let record = self.inner.register_cron(schedule).await?;
            if self
                .lose_cron_registration_reply
                .swap(false, Ordering::AcqRel)
            {
                return Err(TaskStoreError::CronCommitUnknown(record.admission.id));
            }
            Ok(record)
        })
    }
    fn get_cron(
        &self,
        id: CronScheduleId,
    ) -> TaskFuture<'_, Result<Option<StoredCronSchedule>, TaskStoreError>> {
        self.inner.get_cron(id)
    }
    fn scan_cron(&self, request: CronScan) -> TaskFuture<'_, Result<CronDue, TaskStoreError>> {
        let failing =
            self.fail_cron_scans
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                    left.checked_sub(1)
                });
        match failing {
            Ok(_) => Box::pin(async { Err(TaskStoreError::Unavailable) }),
            Err(_) => self.inner.scan_cron(request),
        }
    }
    fn advance_cron(&self, advance: CronAdvance) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            let id = advance.id;
            let accepted = self.inner.advance_cron(advance).await?;
            if accepted && self.lose_cron_advance_reply.swap(false, Ordering::AcqRel) {
                return Err(TaskStoreError::CronCommitUnknown(id));
            }
            Ok(accepted)
        })
    }
    fn cancel_cron(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.cancel_cron(id, incarnation, retention, actor)
    }
    fn cancel_cron_at(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
        next_due_unix_millis: Option<i64>,
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            let rival = self.advance_before_cron_cancel.lock().unwrap().take();
            if let Some(rival) = rival {
                let task = rival.task.id;
                assert!(self.inner.advance_cron(rival).await?);
                // 竞争触发的 Task 在认领读取 occurrence 之前已结束且过了保留期。
                let expired = Duration::from_millis(1);
                self.inner
                    .cancel(task, Bytes::new(), expired, Actor::system())
                    .await?;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let cancelled = self
                .inner
                .cancel_cron_at(id, incarnation, next_due_unix_millis, retention, actor)
                .await?;
            if self
                .fail_clock_after_cron_cancel
                .swap(false, Ordering::AcqRel)
            {
                self.fail_cron_clock.store(true, Ordering::Release);
            }
            let rival = self.register_after_cron_cancel.lock().unwrap().take();
            if let Some(rival) = rival {
                self.inner.register_cron(rival).await?;
            }
            Ok(cancelled)
        })
    }
    fn cron_occurrences(
        &self,
        query: CronOccurrenceQuery,
    ) -> TaskFuture<'_, Result<Vec<StoredCronOccurrence>, TaskStoreError>> {
        self.inner.cron_occurrences(query)
    }
}
