use super::FaultStore;
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_task::storage::{
    CronAdmission, CronAdvance, CronCatalog, CronDue, CronList, CronOccurrenceQuery, CronScan,
    CronStore, StoredCronOccurrence, StoredCronSchedule, TaskStore, TaskStoreError,
};
use kxed_task::{CronScheduleId, TaskFuture};
use std::sync::atomic::Ordering;
use std::time::Duration;

impl CronStore for FaultStore {
    fn clock_unix_millis(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>> {
        if self.fail_cron_clock.swap(false, Ordering::AcqRel) {
            return Box::pin(async { Err(TaskStoreError::Unavailable) });
        }
        let lag = self.lag_cron_clock_millis.load(Ordering::Acquire);
        Box::pin(async move { Ok(self.inner.clock_unix_millis().await? - lag) })
    }
    fn register_cron(
        &self,
        schedule: CronAdmission,
    ) -> TaskFuture<'_, Result<StoredCronSchedule, TaskStoreError>> {
        Box::pin(async move {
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
        if self.corrupt_cron_scan.load(Ordering::Acquire) {
            return Box::pin(async { Err(TaskStoreError::CorruptRecord) });
        }
        let failing =
            self.fail_cron_scans
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                    left.checked_sub(1)
                });
        let now = tokio::time::Instant::now();
        let mut retry = self.cron_scan_retry.lock().unwrap();
        match failing {
            Ok(_) => {
                *retry = (Some(now), None);
                Box::pin(async { Err(TaskStoreError::Unavailable) })
            }
            Err(_) => {
                if retry.0.is_some() && retry.1.is_none() {
                    retry.1 = Some(now);
                }
                self.inner.scan_cron(request)
            }
        }
    }
    fn advance_cron(&self, advance: CronAdvance) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            let id = advance.id;
            let failing = self.fail_first_cron_schedule.load(Ordering::Acquire)
                && *self.failing_cron.lock().unwrap().get_or_insert(id) == id;
            if failing {
                return Err(TaskStoreError::Unavailable);
            }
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
        let take = |budget: &std::sync::atomic::AtomicUsize| {
            budget
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                    left.checked_sub(1)
                })
                .is_ok()
        };
        if take(&self.fail_cron_cancels) || !take(&self.cron_cancels_before_failure) {
            return Box::pin(async { Err(TaskStoreError::Unavailable) });
        }
        self.inner.cancel_cron(id, incarnation, retention, actor)
    }
    fn replace_cron(
        &self,
        schedule: CronAdmission,
        incarnation: [u8; 16],
        next_due_unix_millis: Option<i64>,
    ) -> TaskFuture<'_, Result<Option<StoredCronSchedule>, TaskStoreError>> {
        Box::pin(async move {
            let rival = self.advance_before_cron_replace.lock().unwrap().take();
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
            let rival = self.replace_before_cron_replace.lock().unwrap().take();
            if let Some(rival) = rival {
                let replaced = self
                    .inner
                    .replace_cron(rival, incarnation, next_due_unix_millis)
                    .await?;
                assert!(replaced.is_some());
            }
            let id = schedule.id;
            let replaced = self
                .inner
                .replace_cron(schedule, incarnation, next_due_unix_millis)
                .await?;
            if self
                .fail_clock_after_cron_replace
                .swap(false, Ordering::AcqRel)
            {
                self.fail_cron_clock.store(true, Ordering::Release);
            }
            if replaced.is_some() && self.lose_cron_replace_reply.swap(false, Ordering::AcqRel) {
                return Err(TaskStoreError::CronCommitUnknown(id));
            }
            Ok(replaced)
        })
    }
    fn cron_occurrences(
        &self,
        query: CronOccurrenceQuery,
    ) -> TaskFuture<'_, Result<Vec<StoredCronOccurrence>, TaskStoreError>> {
        self.inner.cron_occurrences(query)
    }
    fn list_cron(
        &self,
        request: CronList,
    ) -> TaskFuture<'_, Result<Vec<StoredCronSchedule>, TaskStoreError>> {
        self.inner.list_cron(request)
    }
    fn cron_catalog(
        &self,
        request: CronCatalog,
    ) -> TaskFuture<'_, Result<Vec<StoredCronSchedule>, TaskStoreError>> {
        self.inner.cron_catalog(request)
    }
}
