use crate::cron::identity::{derive_schedule_id_parts, occurrence_key, stored_occurrence_task_id};
use crate::durable::envelope::Envelope;
use crate::storage::{StoredCronSchedule, TaskAdmission, TaskStoreError, MAX_STORED_TASK_BYTES};
use crate::{
    CronOccurrenceId, CronSchedule, CronScheduleId, IdempotencyKey, RetryPolicy, TaskAffinity,
    TaskMode, TaskOptions, TaskOrigin,
};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use std::time::{Duration, UNIX_EPOCH};

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Template {
    format: u8,
    pub mode: TaskMode,
    pub schedule: CronSchedule,
    pub payload: Bytes,
    retry: RetryPolicy,
    key: Option<IdempotencyKey>,
    affinity: Option<TaskAffinity>,
    result_limit: usize,
    timeout: Option<Duration>,
}

impl Template {
    pub fn new(
        mode: TaskMode,
        schedule: CronSchedule,
        payload: Bytes,
        options: &TaskOptions,
    ) -> Self {
        Self {
            format: format_of(&schedule),
            mode,
            schedule,
            payload,
            retry: options.retry(),
            key: options.idempotency_key().cloned(),
            affinity: options.affinity().cloned(),
            result_limit: options.max_encoded_result_bytes(),
            timeout: options.timeout(),
        }
    }

    pub fn encode(&self) -> Result<Bytes, TaskStoreError> {
        crate::codec::encode_bounded(self, MAX_STORED_TASK_BYTES)
            .map_err(|_| TaskStoreError::InvalidRecord)
    }

    pub fn decode(input: &[u8]) -> Result<Self, TaskStoreError> {
        if input.len() > MAX_STORED_TASK_BYTES {
            return Err(TaskStoreError::CorruptRecord);
        }
        let template: Self =
            postcard::from_bytes(input).map_err(|_| TaskStoreError::CorruptRecord)?;
        if template.format != format_of(&template.schedule) {
            return Err(TaskStoreError::CorruptRecord);
        }
        template
            .options()?
            .validate_cron_wire()
            .map_err(|_| TaskStoreError::CorruptRecord)?;
        Ok(template)
    }

    pub fn options(&self) -> Result<TaskOptions, TaskStoreError> {
        let mut options = TaskOptions::new(self.result_limit)
            .map_err(|_| TaskStoreError::CorruptRecord)?
            .with_retry(self.retry);
        if let Some(key) = &self.key {
            options = options.with_idempotency_key(key.clone());
        }
        if let Some(affinity) = &self.affinity {
            options = options.with_affinity(affinity.clone());
        }
        if let Some(timeout) = self.timeout {
            options = options
                .with_timeout(timeout)
                .map_err(|_| TaskStoreError::CorruptRecord)?;
        }
        Ok(options)
    }

    pub fn id(&self, identity: &str, version: u32) -> Result<CronScheduleId, TaskStoreError> {
        Ok(derive_schedule_id_parts(
            identity,
            version,
            &self.schedule.persisted_identity(),
            &self.payload,
            &self.options()?,
        ))
    }

    pub fn next_after(&self, after: i64) -> Result<Option<i64>, TaskStoreError> {
        let after: DateTime<Utc> =
            DateTime::from_timestamp_millis(after).ok_or(TaskStoreError::CorruptRecord)?;
        Ok(self
            .schedule
            .compiled()
            .after(&after)
            .next()
            .map(|next| next.timestamp_millis()))
    }

    pub fn task(
        &self,
        schedule: &StoredCronSchedule,
        due: i64,
        now: i64,
    ) -> Result<TaskAdmission, TaskStoreError> {
        let input = self.instance_input(
            schedule.admission.id,
            &schedule.admission.task_type.identity,
            due,
            now,
        )?;
        Ok(TaskAdmission {
            id: stored_occurrence_task_id(
                CronOccurrenceId::new(schedule.admission.id, due),
                schedule.incarnation,
            ),
            task_type: schedule.admission.task_type.clone(),
            fingerprint: blake3::derive_key("kxed.task.cron.persisted-admission.v1", &input),
            input,
            due_unix_millis: due,
            scheduled: true,
            idempotency: None,
            actor: kxed_core::audit::Actor::cron(),
        })
    }

    pub fn instance_input(
        &self,
        id: CronScheduleId,
        identity: &str,
        due: i64,
        now: i64,
    ) -> Result<Bytes, TaskStoreError> {
        let occurrence = CronOccurrenceId::new(id, due);
        let mut options = self.options()?;
        options.replace_idempotency_key(occurrence_key(identity, self.key.as_ref(), occurrence));
        let now = u64::try_from(now).map_err(|_| TaskStoreError::CorruptRecord)?;
        let time = UNIX_EPOCH
            .checked_add(Duration::from_millis(now))
            .ok_or(TaskStoreError::CorruptRecord)?;
        let deadline = self
            .timeout
            .map(|timeout| {
                time.checked_add(timeout)
                    .ok_or(TaskStoreError::CorruptRecord)
            })
            .transpose()?;
        let envelope = Envelope::new(
            self.mode,
            self.payload.clone(),
            TaskOrigin::Cron(occurrence),
            deadline,
            &options,
        );
        envelope.encode()
    }
}

/// format 3 保存需按 crontab 换算星期的 5 field 原文，旧版本读到时按损坏拒绝，不会用旧语义触发。
fn format_of(schedule: &CronSchedule) -> u8 {
    if schedule.as_str() == schedule.normalized() {
        2
    } else {
        3
    }
}
