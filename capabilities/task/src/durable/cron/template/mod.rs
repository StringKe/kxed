use crate::cron::schedule_id::{
    derive_named_schedule_id, derive_policy_schedule_id, derive_schedule_id_parts, occurrence_key,
    stored_occurrence_task_id,
};
use crate::durable::envelope::{unix_ms, Envelope};
use crate::storage::{StoredCronSchedule, TaskAdmission, TaskStoreError, MAX_STORED_TASK_BYTES};
use crate::{
    CronMisfire, CronOccurrenceId, CronOverlap, CronSchedule, CronScheduleId, IdempotencyKey,
    RetryPolicy, TaskAffinity, TaskMode, TaskOptions, TaskOrigin,
};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use std::time::{Duration, SystemTime};
use tail::{Tail, TAIL_FIELDS};

mod tail;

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
    tail: Tail,
}

impl Template {
    pub fn new(
        mode: TaskMode,
        schedule: CronSchedule,
        payload: Bytes,
        options: &TaskOptions,
    ) -> Self {
        let tail = Tail {
            misfire: schedule.misfire().wire(),
            overlap: schedule.overlap().wire(),
            ..Tail::default()
        };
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
            tail,
        }
    }

    pub fn with_name(mut self, name: &str) -> Self {
        self.tail.name = Some(name.to_owned());
        self
    }

    /// `App::cron` 声明的计划，启动对账只取消这一类；只对命名模板生效。
    pub fn managed(mut self, managed: bool) -> Self {
        self.tail.managed = managed && self.tail.name.is_some();
        if !self.tail.managed {
            self.tail.generation = 0;
        }
        self
    }

    /// 声明者的 `App::cron` 代次，启动对账不取消代次更高的计划；只对带 App 标记的模板生效。
    pub fn generation(mut self, generation: u64) -> Self {
        self.tail.generation = if self.tail.managed { generation } else { 0 };
        self
    }

    /// 只差 misfire 或 overlap 的两份模板触发集合相同，换策略时沿用旧游标。
    pub fn with_policy_of(mut self, other: &Self) -> Self {
        self.tail.misfire = other.tail.misfire;
        self.tail.overlap = other.tail.overlap;
        self
    }

    pub fn name(&self) -> Option<&str> {
        self.tail.name.as_deref()
    }

    pub fn is_managed(&self) -> bool {
        self.tail.managed
    }

    pub fn declared_generation(&self) -> u64 {
        self.tail.generation
    }

    pub fn misfire(&self) -> CronMisfire {
        self.tail.misfire().unwrap_or_default()
    }

    pub fn overlap(&self) -> CronOverlap {
        self.tail.overlap().unwrap_or_default()
    }

    fn has_policy(&self) -> bool {
        self.tail.misfire != 0 || self.tail.overlap != 0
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
            tail: self.tail.clone(),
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
        // 尾字段缺省时不写：缺几个就补几个零字节，其余截断仍按损坏拒绝。
        let template: Self = (0..=TAIL_FIELDS)
            .find_map(|missing| {
                postcard::from_bytes(&[input, &[0_u8; TAIL_FIELDS][..missing]].concat()).ok()
            })
            .ok_or(TaskStoreError::CorruptRecord)?;
        let expected = format_of(&template.schedule);
        let engine = |format: u8| format == ENGINE_FORMAT || format == ENGINE_CLAIMED_FORMAT;
        if template.format != expected && !(engine(template.format) && engine(expected)) {
            return Err(TaskStoreError::CorruptRecord);
        }
        let tail = &template.tail;
        let named = tail.name.as_deref().map(crate::cron::name_fits);
        let orphan_generation = tail.generation != 0 && !tail.managed;
        if named == Some(false)
            || (tail.managed && named.is_none())
            || orphan_generation
            || tail.misfire().is_none()
            || tail.overlap().is_none()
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
    pub fn is_same_plan(&self, stored: &Self) -> bool {
        self.mode == stored.mode
            && self.payload == stored.payload
            && self.retry == stored.retry
            && self.key == stored.key
            && self.affinity == stored.affinity
            && self.result_limit == stored.result_limit
            && self.timeout == stored.timeout
            && self.tail == stored.tail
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

    pub fn id(&self, task: &str, version: u32) -> Result<CronScheduleId, TaskStoreError> {
        if let Some(name) = &self.tail.name {
            return Ok(derive_named_schedule_id(task, version, name));
        }
        let content = derive_schedule_id_parts(
            task,
            version,
            &self.schedule.persisted_expression(),
            &self.payload,
            &self.options()?,
        );
        if self.has_policy() {
            let policy = [self.tail.misfire, self.tail.overlap];
            return Ok(derive_policy_schedule_id(content, policy));
        }
        Ok(content)
    }

    /// `[floor, now]` 内最后一个 occurrence，`floor` 是存储里的游标。
    pub fn latest_until(&self, floor: i64, now: i64) -> Result<i64, TaskStoreError> {
        let at = |millis: i64| {
            DateTime::from_timestamp_millis(millis).ok_or(TaskStoreError::CorruptRecord)
        };
        Ok(self
            .schedule
            .compiled()
            .latest_until(at(floor)?, at(now)?)
            .timestamp_millis())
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
            &schedule.admission.task_type.name,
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
            // 计划时刻取自存储时钟，执行端却按本机墙钟换算 due；存储时钟超前本机时只有写成本机此刻，occurrence 才不会持着租约再等一段时钟差。
            due_unix_ms: due.min(unix_ms(SystemTime::now())?),
            scheduled: true,
            idempotency: None,
            actor: kxed_core::audit::Actor::cron(),
            priority,
            trace: None,
            exclusive: None,
            unique: None,
        })
    }

    /// deadline 以本机时钟起算：执行端按本机时钟把它换成单调时刻，与普通 Task 由提交方本机时钟起算一致。
    /// 若以数据库时钟起算，数据库与执行端的时钟差会直接增减 `timeout`，差值超过 `timeout` 时 occurrence 一开始就超时。
    pub fn instance_input(
        &self,
        id: CronScheduleId,
        task: &str,
        due: i64,
    ) -> Result<Bytes, TaskStoreError> {
        let occurrence = CronOccurrenceId::new(id, due);
        let mut options = self.options()?;
        options.replace_idempotency_key(occurrence_key(task, self.key.as_ref(), occurrence));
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
mod tests;
