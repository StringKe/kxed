use super::{
    StoredTaskType, TaskAdmission, TaskStoreError, MAX_STORED_TASK_BYTES, MAX_STORE_CLAIM_BATCH,
};
use crate::{CronOccurrenceId, CronScheduleId, TaskFuture, TaskId, MAX_CRON_OCCURRENCE_PAGE};
use bytes::Bytes;
use kxed_core::audit::Actor;
use std::time::Duration;

#[derive(Clone)]
pub struct CronAdmission {
    pub id: CronScheduleId,
    pub task_type: StoredTaskType,
    pub input: Bytes,
    pub fingerprint: [u8; 32],
    pub first_due_unix_millis: i64,
    pub actor: Actor,
}

impl CronAdmission {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        if !self.task_type.is_valid()
            || self.input.len() > MAX_STORED_TASK_BYTES
            || self.first_due_unix_millis < 0
        {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct StoredCronSchedule {
    pub admission: CronAdmission,
    pub incarnation: [u8; 16],
    pub next_due_unix_millis: Option<i64>,
    pub cancelled: bool,
}

#[derive(Clone)]
pub struct CronScan {
    pub declarations: Vec<StoredTaskType>,
    pub limit: usize,
}

impl CronScan {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        if !(1..=MAX_STORE_CLAIM_BATCH).contains(&self.limit)
            || self.declarations.is_empty()
            || self.declarations.len() > 4096
            || self
                .declarations
                .iter()
                .any(|declaration| !declaration.is_valid())
        {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(())
    }
}

pub struct CronDue {
    pub now_unix_millis: i64,
    pub schedules: Vec<StoredCronSchedule>,
}

#[derive(Clone)]
pub struct CronAdvance {
    pub id: CronScheduleId,
    pub incarnation: [u8; 16],
    pub scheduled_unix_millis: i64,
    pub next_due_unix_millis: Option<i64>,
    pub task: TaskAdmission,
    pub retention: Duration,
}

impl CronAdvance {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        self.task.validate()?;
        if self.scheduled_unix_millis < 0
            || self
                .next_due_unix_millis
                .is_some_and(|next| next <= self.scheduled_unix_millis)
            || self.task.idempotency.is_some()
        {
            return Err(TaskStoreError::InvalidRecord);
        }
        retention_millis(self.retention).map(drop)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoredCronOccurrence {
    pub id: CronOccurrenceId,
    pub task_id: TaskId,
}

#[derive(Clone, Copy)]
pub struct CronOccurrenceQuery {
    pub id: CronScheduleId,
    pub incarnation: [u8; 16],
    pub after: Option<CronOccurrenceId>,
    pub limit: usize,
}

impl CronOccurrenceQuery {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        if !(1..=MAX_CRON_OCCURRENCE_PAGE).contains(&self.limit)
            || self
                .after
                .is_some_and(|after| after.schedule_id() != self.id || after.sequence() != 0)
        {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(())
    }
}

pub(super) fn retention_millis(duration: Duration) -> Result<i64, TaskStoreError> {
    let millis = i64::try_from(duration.as_millis()).map_err(|_| TaskStoreError::InvalidRecord)?;
    if millis <= 0 {
        return Err(TaskStoreError::InvalidRecord);
    }
    Ok(millis)
}

/// 游标推进、occurrence 和 Task 接纳必须在同一事务提交，旧代次不能产生新任务。
pub trait CronStore: Send + Sync + 'static {
    fn clock_unix_millis(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>>;
    fn register_cron(
        &self,
        schedule: CronAdmission,
    ) -> TaskFuture<'_, Result<StoredCronSchedule, TaskStoreError>>;
    fn get_cron(
        &self,
        id: CronScheduleId,
    ) -> TaskFuture<'_, Result<Option<StoredCronSchedule>, TaskStoreError>>;
    fn scan_cron(&self, request: CronScan) -> TaskFuture<'_, Result<CronDue, TaskStoreError>>;
    fn advance_cron(&self, advance: CronAdvance) -> TaskFuture<'_, Result<bool, TaskStoreError>>;
    fn cancel_cron(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>>;
    fn cron_occurrences(
        &self,
        query: CronOccurrenceQuery,
    ) -> TaskFuture<'_, Result<Vec<StoredCronOccurrence>, TaskStoreError>>;
}
