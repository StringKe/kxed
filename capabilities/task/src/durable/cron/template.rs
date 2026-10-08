use crate::cron::identity::{
    derive_named_schedule_id, derive_schedule_id_parts, occurrence_key, stored_occurrence_task_id,
};
use crate::durable::envelope::Envelope;
use crate::storage::{StoredCronSchedule, TaskAdmission, TaskStoreError, MAX_STORED_TASK_BYTES};
use crate::{
    CronOccurrenceId, CronSchedule, CronScheduleId, IdempotencyKey, RetryPolicy, TaskAffinity,
    TaskMode, TaskOptions, TaskOrigin,
};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use std::time::{Duration, SystemTime};

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Template {
    format: u8,
    pub mode: TaskMode,
    #[serde(deserialize_with = "crate::trigger::deserialize_stored")]
    pub schedule: CronSchedule,
    pub payload: Bytes,
    retry: RetryPolicy,
    key: Option<IdempotencyKey>,
    affinity: Option<TaskAffinity>,
    result_limit: usize,
    timeout: Option<Duration>,
    /// 尾字段：未命名模板一个字节都不追加，已落库的模板与内容派生的 id 因此不变。
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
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
            result_limit: options.result_limit(),
            timeout: options.timeout(),
            name: None,
        }
    }

    pub fn with_name(mut self, name: &str) -> Self {
        self.name = Some(name.to_owned());
        self
    }

    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn encode(&self) -> Result<Bytes, TaskStoreError> {
        crate::codec::encode_bounded(self, MAX_STORED_TASK_BYTES)
            .map_err(|_| TaskStoreError::InvalidRecord)
    }

    /// 星期换算之前的版本对 5 field 与其 7 field 字面展开写入相同的 format 2 字节，升级后据此识别待认领的旧记录。
    pub fn legacy_encoding(&self) -> Result<Option<Bytes>, TaskStoreError> {
        if self.format == ENGINE_FORMAT || self.format == ZONED_FORMAT {
            return Ok(None);
        }
        let Ok(schedule) = self.schedule.literal_expansion() else {
            return Ok(None);
        };
        let legacy = Self {
            format: ENGINE_FORMAT,
            mode: self.mode,
            schedule,
            payload: self.payload.clone(),
            retry: self.retry,
            key: self.key.clone(),
            affinity: self.affinity.clone(),
            result_limit: self.result_limit,
            timeout: self.timeout,
            name: self.name.clone(),
        };
        legacy.encode().map(Some)
    }

    /// format 4 与其认领的 format 2 旧记录触发集合相同，旧游标对新模板仍然有效。
    pub fn fires_like_legacy(&self) -> bool {
        self.format == ENGINE_CLAIMED_FORMAT
    }

    /// 当前版本对这类计划写 format 4，仍是 format 2 的记录只能是换算前落库、尚未被认领的旧记录。
    pub fn awaits_claim(&self) -> bool {
        self.format == ENGINE_FORMAT && self.schedule.shadows_crontab()
    }

    pub fn decode(input: &[u8]) -> Result<Self, TaskStoreError> {
        if input.len() > MAX_STORED_TASK_BYTES {
            return Err(TaskStoreError::CorruptRecord);
        }
        // 未命名模板不写 `name` 的 Option 标记，只补这一个零字节，其余截断仍按损坏拒绝。
        let template: Self = postcard::from_bytes(input)
            .or_else(|_| postcard::from_bytes(&[input, &[0_u8][..]].concat()))
            .map_err(|_| TaskStoreError::CorruptRecord)?;
        let expected = format_of(&template.schedule);
        let engine = |format: u8| format == ENGINE_FORMAT || format == ENGINE_CLAIMED_FORMAT;
        if template.format != expected && !(engine(template.format) && engine(expected)) {
            return Err(TaskStoreError::CorruptRecord);
        }
        if template
            .name
            .as_ref()
            .is_some_and(|name| name.is_empty() || name.len() > crate::MAX_CRON_NAME_BYTES)
        {
            return Err(TaskStoreError::CorruptRecord);
        }
        template
            .options()?
            .validate_cron_wire()
            .map_err(|_| TaskStoreError::CorruptRecord)?;
        Ok(template)
    }

    /// 触发集合、载荷与选项都相同即为同一计划；按字符串判定换算的版本曾对等价星期写法写下 format 3 原文或 format 4 标记。
    pub fn same_plan(&self, stored: &Self) -> bool {
        self.mode == stored.mode
            && self.payload == stored.payload
            && self.retry == stored.retry
            && self.key == stored.key
            && self.affinity == stored.affinity
            && self.result_limit == stored.result_limit
            && self.timeout == stored.timeout
            && self.name == stored.name
            && self.schedule.same_occurrences(&stored.schedule)
    }

    pub fn options(&self) -> Result<TaskOptions, TaskStoreError> {
        let options = TaskOptions::default().with_max_result(self.result_limit);
        options
            .validate()
            .map_err(|_| TaskStoreError::CorruptRecord)?;
        let mut options = options.with_retry(self.retry);
        if let Some(key) = &self.key {
            options = options.with_idempotency_key(key.clone());
        }
        if let Some(affinity) = &self.affinity {
            options = options.with_affinity(affinity.clone());
        }
        if let Some(timeout) = self.timeout {
            if timeout.is_zero() || timeout > crate::MAX_EXECUTION_TIMEOUT {
                return Err(TaskStoreError::CorruptRecord);
            }
            options = options.with_timeout(timeout);
        }
        Ok(options)
    }

    pub fn id(&self, identity: &str, version: u32) -> Result<CronScheduleId, TaskStoreError> {
        if let Some(name) = &self.name {
            return Ok(derive_named_schedule_id(identity, version, name));
        }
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

    /// Cron occurrence 用声明的优先级，模板不另存优先级。
    pub fn task(
        &self,
        schedule: &StoredCronSchedule,
        due: i64,
        priority: crate::TaskPriority,
    ) -> Result<TaskAdmission, TaskStoreError> {
        let input = self.instance_input(
            schedule.admission.id,
            &schedule.admission.task_type.identity,
            due,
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
            priority,
            trace: None,
        })
    }

    /// deadline 以本机时钟起算：执行端按本机时钟把它换成单调时刻，与普通 Task 由提交方本机时钟起算一致。
    /// 若以数据库时钟起算，数据库与执行端的时钟差会直接增减 `timeout`，差值超过 `timeout` 时 occurrence 一开始就超时。
    pub fn instance_input(
        &self,
        id: CronScheduleId,
        identity: &str,
        due: i64,
    ) -> Result<Bytes, TaskStoreError> {
        let occurrence = CronOccurrenceId::new(id, due);
        let mut options = self.options()?;
        options.replace_idempotency_key(occurrence_key(identity, self.key.as_ref(), occurrence));
        let now = SystemTime::now();
        let deadline = self
            .timeout
            .map(|timeout| {
                now.checked_add(timeout)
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

const ENGINE_FORMAT: u8 = 2;
const CRONTAB_FORMAT: u8 = 3;
const ENGINE_CLAIMED_FORMAT: u8 = 4;
const ZONED_FORMAT: u8 = 5;

/// format 3 保存需按 crontab 换算星期的 5 field 原文；format 4 标记当前版本以 7 field 注册、与 5 field 字面展开同 id 的计划；format 5 是带 `CRON_TZ=` 的计划。
/// 三者在旧版本读到时按损坏拒绝，不会用旧语义触发；format 4 与 format 2 的触发语义相同，读取时互相接受。
fn format_of(schedule: &CronSchedule) -> u8 {
    if schedule.time_zone().is_some() {
        ZONED_FORMAT
    } else if schedule.as_str() != schedule.normalized() {
        CRONTAB_FORMAT
    } else if schedule.shadows_crontab() {
        ENGINE_CLAIMED_FORMAT
    } else {
        ENGINE_FORMAT
    }
}

#[cfg(test)]
mod tests {
    use super::{Template, ZONED_FORMAT};
    use crate::{CronSchedule, TaskMode, TaskOptions};
    use bytes::Bytes;
    use chrono::DateTime;

    fn template(expression: &str) -> Template {
        let options = TaskOptions::default().with_max_result(4096);
        let schedule = CronSchedule::parse(expression).unwrap().persisted();
        Template::new(
            TaskMode::Normal,
            schedule,
            Bytes::from_static(b"payload"),
            &options,
        )
    }

    fn millis(text: &str) -> i64 {
        DateTime::parse_from_rfc3339(text)
            .unwrap()
            .timestamp_millis()
    }

    #[test]
    fn zoned_template_round_trips_and_fires_like_the_runtime_schedule() {
        let zoned = template("CRON_TZ=Europe/London 0 30 1 * * *");
        assert_eq!(zoned.format, ZONED_FORMAT);
        assert!(zoned.legacy_encoding().unwrap().is_none());
        assert!(!zoned.awaits_claim() && !zoned.fires_like_legacy());
        let decoded = Template::decode(&zoned.encode().unwrap()).unwrap();
        assert_eq!(decoded.schedule, zoned.schedule);
        assert!(decoded.same_plan(&zoned));
        let first = decoded
            .next_after(millis("2026-10-24T12:00:00Z"))
            .unwrap()
            .unwrap();
        assert_eq!(first, millis("2026-10-25T00:30:00Z"));
        let second = decoded.next_after(first).unwrap().unwrap();
        assert_eq!(second, millis("2026-10-26T01:30:00Z"));
        let runtime = zoned.schedule.compiled();
        let from_runtime = runtime.next_after(
            std::time::UNIX_EPOCH + std::time::Duration::from_millis(u64::try_from(first).unwrap()),
        );
        assert_eq!(
            from_runtime.map(|next| DateTime::<chrono::Utc>::from(next).timestamp_millis()),
            Some(second)
        );
    }

    #[test]
    fn zone_changes_the_persisted_plan() {
        let plain = template("30 1 * * *");
        let zoned = template("CRON_TZ=Europe/London 30 1 * * *");
        assert!(!zoned.same_plan(&plain));
        let options = plain.options().unwrap();
        assert_ne!(
            crate::cron::identity::derive_schedule_id_parts(
                "t",
                1,
                &plain.schedule.persisted_identity(),
                &plain.payload,
                &options
            ),
            crate::cron::identity::derive_schedule_id_parts(
                "t",
                1,
                &zoned.schedule.persisted_identity(),
                &zoned.payload,
                &options
            )
        );
    }
}
