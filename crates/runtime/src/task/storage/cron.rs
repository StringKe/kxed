use super::{
    StoredTaskType, TaskAdmission, TaskStoreError, MAX_STORED_TASK_BYTES, MAX_STORE_CLAIM_BATCH,
    MAX_STORE_DECLARATIONS,
};
use crate::task::{
    CronOccurrenceId, CronScheduleId, TaskFuture, TaskId, MAX_CRON_OCCURRENCE_PAGE,
    MAX_CRON_SCHEDULE_PAGE,
};
use bytes::Bytes;
use kxed_core::audit::Actor;
use std::time::Duration;

/// 提交注册的 Cron 周期计划接纳记录。
#[derive(Clone)]
pub struct CronAdmission {
    pub id: CronScheduleId,
    pub task_type: StoredTaskType,
    pub input: Bytes,
    pub fingerprint: [u8; 32],
    pub first_due_unix_ms: i64,
    pub actor: Actor,
}

impl CronAdmission {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        if !self.task_type.is_valid()
            || self.input.len() > MAX_STORED_TASK_BYTES
            || self.first_due_unix_ms < 0
        {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(())
    }
}

/// 存储中的 Cron 周期计划快照。
#[derive(Clone)]
pub struct StoredCronSchedule {
    pub admission: CronAdmission,
    pub incarnation: [u8; 16],
    pub next_due_unix_ms: Option<i64>,
    pub cancelled: bool,
}

/// 单次 `scan_cron` 排除列表的容量上限。
pub const MAX_CRON_SCAN_EXCLUDED: usize = 1024;

/// 到期 Cron 计划扫描请求。
#[derive(Clone)]
pub struct CronScan {
    pub declarations: Vec<StoredTaskType>,
    pub limit: usize,
    /// 本机暂时跳过的 (id, incarnation)；它们的游标不推进，不排除就会一直占满扫描页。
    pub excluded: Vec<(CronScheduleId, [u8; 16])>,
}

impl CronScan {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        if !(1..=MAX_STORE_CLAIM_BATCH).contains(&self.limit)
            || self.declarations.is_empty()
            || self.declarations.len() > MAX_STORE_DECLARATIONS
            || self.excluded.len() > MAX_CRON_SCAN_EXCLUDED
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

/// 到期 Cron 扫描结果与当前存储时钟快照。
#[non_exhaustive]
pub struct CronDue {
    pub now_unix_ms: i64,
    pub schedules: Vec<StoredCronSchedule>,
    /// 到期但内容无法解码、只读得出 `(id, incarnation)` 的行；runtime 把它们并入排除表，单行损坏不拖停整个 namespace。
    pub corrupt: Vec<(CronScheduleId, [u8; 16])>,
}

impl CronDue {
    pub fn new(now_unix_ms: i64, schedules: Vec<StoredCronSchedule>) -> Self {
        Self {
            now_unix_ms,
            schedules,
            corrupt: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_corrupt(mut self, corrupt: Vec<(CronScheduleId, [u8; 16])>) -> Self {
        self.corrupt = corrupt;
        self
    }
}

/// Cron 计划游标推进与触发任务原子接纳请求。
#[derive(Clone)]
pub struct CronAdvance {
    pub id: CronScheduleId,
    pub incarnation: [u8; 16],
    pub scheduled_unix_ms: i64,
    pub next_due_unix_ms: Option<i64>,
    pub task: TaskAdmission,
    pub retention: Duration,
    /// `false` 时仅将游标从 `scheduled_unix_ms` 移至 `next_due_unix_ms` 而跳过本次触发：不写入触发记录且不接纳 `task`（`task` 仅用于核对声明）。
    pub admit: bool,
}

impl CronAdvance {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        self.task.validate()?;
        if self.scheduled_unix_ms < 0
            || self
                .next_due_unix_ms
                .is_some_and(|next| next <= self.scheduled_unix_ms)
            || self.task.idempotency.is_some()
        {
            return Err(TaskStoreError::InvalidRecord);
        }
        retention_ms(self.retention).map(drop)
    }
}

/// 已触发的 Cron 执行记录与对应任务 ID。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoredCronOccurrence {
    pub id: CronOccurrenceId,
    pub task_id: TaskId,
}

/// 指定 Cron 计划代次的触发历史分页查询参数。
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

/// 一类声明下仍会触发（未取消、未耗尽）的计划，按 id 升序分页。
#[derive(Clone)]
pub struct CronList {
    pub task_type: StoredTaskType,
    pub after: Option<CronScheduleId>,
    pub limit: usize,
}

impl CronList {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        if !(1..=MAX_CRON_SCHEDULE_PAGE).contains(&self.limit) || !self.task_type.is_valid() {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(())
    }
}

/// 运维目录分页查询参数：按 ID 升序列出未取消且未耗尽的计划（无论当前进程是否注册该声明）；`tasks` 为 `None` 时列出全部，否则按存储声明名精确筛选。
#[derive(Clone)]
pub struct CronCatalog {
    pub tasks: Option<Vec<String>>,
    pub after: Option<CronScheduleId>,
    pub limit: usize,
}

impl CronCatalog {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        let tasks = self.tasks.as_ref().is_none_or(|tasks| {
            (1..=MAX_STORE_DECLARATIONS).contains(&tasks.len())
                && tasks.iter().all(|name| super::valid_name(name))
        });
        if !(1..=MAX_CRON_SCHEDULE_PAGE).contains(&self.limit) || !tasks {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(())
    }
}

/// `finish`、`cancel`、`cancel_cron` 与 Cron advance 的保留期规则：至少 1ms，按毫秒取整。
pub fn retention_ms(duration: Duration) -> Result<i64, TaskStoreError> {
    let millis = i64::try_from(duration.as_millis()).map_err(|_| TaskStoreError::InvalidRecord)?;
    if millis <= 0 {
        return Err(TaskStoreError::InvalidRecord);
    }
    Ok(millis)
}

/// Cron 周期计划存储契约：游标推进、触发记录与任务接纳必须在同一原子操作中提交，低代次不得产生新任务。
pub trait CronStore: Send + Sync + 'static {
    fn clock_unix_ms(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>>;
    fn register_cron(
        &self,
        schedule: CronAdmission,
    ) -> TaskFuture<'_, Result<StoredCronSchedule, TaskStoreError>>;
    fn get_cron(
        &self,
        id: CronScheduleId,
    ) -> TaskFuture<'_, Result<Option<StoredCronSchedule>, TaskStoreError>>;
    fn scan_cron(&self, request: CronScan) -> TaskFuture<'_, Result<CronDue, TaskStoreError>>;
    /// 代次、游标或存储时钟不满足时返回 `Ok(false)`；条件满足但 `task.id` 已被占用时返回 `IdempotencyConflict`，不写入任何记录。
    fn advance_cron(&self, advance: CronAdvance) -> TaskFuture<'_, Result<bool, TaskStoreError>>;
    fn cancel_cron(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>>;
    /// 当 `incarnation` 未取消且游标仍为 `next_due_unix_ms` 时原子替换为 `schedule` 的新代次（与 `advance_cron` 游标围栏互斥，无中间取消态）；若已被推进、取消或替换则返回 `None`。
    fn replace_cron(
        &self,
        schedule: CronAdmission,
        incarnation: [u8; 16],
        next_due_unix_ms: Option<i64>,
    ) -> TaskFuture<'_, Result<Option<StoredCronSchedule>, TaskStoreError>>;
    fn cron_occurrences(
        &self,
        query: CronOccurrenceQuery,
    ) -> TaskFuture<'_, Result<Vec<StoredCronOccurrence>, TaskStoreError>>;
    fn list_cron(
        &self,
        request: CronList,
    ) -> TaskFuture<'_, Result<Vec<StoredCronSchedule>, TaskStoreError>>;
    /// 按全局目录分页读取计划（供 `cron list` 展示含无本地声明的计划），不提供按声明归并的默认实现。
    fn cron_catalog(
        &self,
        request: CronCatalog,
    ) -> TaskFuture<'_, Result<Vec<StoredCronSchedule>, TaskStoreError>>;
    /// 返回指定代次计划时刻最晚的一次触发记录供 `CronOverlap` 判定重叠；默认实现翻至 `cron_occurrences` 末页，内置后端单次倒序读取。
    fn latest_cron_occurrence(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
    ) -> TaskFuture<'_, Result<Option<StoredCronOccurrence>, TaskStoreError>> {
        Box::pin(async move {
            let mut latest = None;
            loop {
                let page = self
                    .cron_occurrences(CronOccurrenceQuery {
                        id,
                        incarnation,
                        after: latest.map(|occurrence: StoredCronOccurrence| occurrence.id),
                        limit: MAX_CRON_OCCURRENCE_PAGE,
                    })
                    .await?;
                let full = page.len() == MAX_CRON_OCCURRENCE_PAGE;
                latest = page.last().copied().or(latest);
                if !full {
                    return Ok(latest);
                }
            }
        })
    }
}
