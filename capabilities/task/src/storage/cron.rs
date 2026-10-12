use super::{
    StoredTaskType, TaskAdmission, TaskStoreError, MAX_STORED_TASK_BYTES, MAX_STORE_CLAIM_BATCH,
    MAX_STORE_DECLARATIONS,
};
use crate::{
    CronOccurrenceId, CronScheduleId, TaskFuture, TaskId, MAX_CRON_OCCURRENCE_PAGE,
    MAX_CRON_SCHEDULE_PAGE,
};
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

pub const MAX_CRON_SCAN_EXCLUDED: usize = 1024;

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

#[non_exhaustive]
pub struct CronDue {
    pub now_unix_millis: i64,
    pub schedules: Vec<StoredCronSchedule>,
    /// 到期但内容无法解码、只读得出 `(id, incarnation)` 的行；runtime 把它们并入排除表，单行损坏不拖停整个 namespace。
    pub corrupt: Vec<(CronScheduleId, [u8; 16])>,
}

impl CronDue {
    pub fn new(now_unix_millis: i64, schedules: Vec<StoredCronSchedule>) -> Self {
        Self {
            now_unix_millis,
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

#[derive(Clone)]
pub struct CronAdvance {
    pub id: CronScheduleId,
    pub incarnation: [u8; 16],
    pub scheduled_unix_millis: i64,
    pub next_due_unix_millis: Option<i64>,
    pub task: TaskAdmission,
    pub retention: Duration,
    /// `false` 时只把游标从 `scheduled_unix_millis` 移到 `next_due_unix_millis`，跳过其间的 occurrence：
    /// 不写 occurrence、不接纳 `task`，`task` 只用来比对声明。
    pub admit: bool,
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

/// 运维列表的一页：`declared` 各声明的计划合在一起按 id 升序；`only_declared` 为假时再加上存储里不属于它们的遗留计划。
#[derive(Clone)]
pub struct CronCatalog {
    pub declared: Vec<StoredTaskType>,
    pub only_declared: bool,
    pub after: Option<CronScheduleId>,
    pub limit: usize,
}

impl CronCatalog {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        let declared = self.declared.iter().all(StoredTaskType::is_valid);
        if !(1..=MAX_CRON_SCHEDULE_PAGE).contains(&self.limit) || !declared {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(())
    }
}

/// `covers_undeclared` 为假表示这个后端只能按声明枚举，遗留计划不在 `schedules` 里。
pub struct CronCatalogPage {
    pub schedules: Vec<StoredCronSchedule>,
    pub covers_undeclared: bool,
}

/// `finish`、`cancel`、`cancel_cron` 与 Cron advance 的保留期规则：至少 1ms，按毫秒取整。
pub fn retention_millis(duration: Duration) -> Result<i64, TaskStoreError> {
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
    /// 代次、游标或存储时钟不满足时返回 `Ok(false)`；条件满足但 `task.id` 已被占用时返回 `IdempotencyConflict`，不写入任何记录。
    fn advance_cron(&self, advance: CronAdvance) -> TaskFuture<'_, Result<bool, TaskStoreError>>;
    fn cancel_cron(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>>;
    /// `incarnation` 代次未取消且游标仍等于读到的 `next_due_unix_millis` 时，原子地换成 `schedule` 的新代次，与 advance 的游标比较互斥。
    /// 没有已取消的中间态，并发认领方重读即看到新代次；被推进、取消或已被替换时返回 None 且不写入。
    fn replace_cron(
        &self,
        schedule: CronAdmission,
        incarnation: [u8; 16],
        next_due_unix_millis: Option<i64>,
    ) -> TaskFuture<'_, Result<Option<StoredCronSchedule>, TaskStoreError>>;
    fn cron_occurrences(
        &self,
        query: CronOccurrenceQuery,
    ) -> TaskFuture<'_, Result<Vec<StoredCronOccurrence>, TaskStoreError>>;
    fn list_cron(
        &self,
        request: CronList,
    ) -> TaskFuture<'_, Result<Vec<StoredCronSchedule>, TaskStoreError>>;
    /// 默认实现各声明各读一页再归并，读取量是声明数乘 `limit`，也看不到遗留计划；SQL 后端用一条查询取全局前 `limit` 条。
    fn cron_catalog(
        &self,
        request: CronCatalog,
    ) -> TaskFuture<'_, Result<CronCatalogPage, TaskStoreError>> {
        Box::pin(async move {
            request.validate()?;
            let mut schedules = Vec::new();
            for task_type in request.declared {
                let page = CronList {
                    task_type,
                    after: request.after,
                    limit: request.limit,
                };
                schedules.extend(self.list_cron(page).await?);
            }
            schedules.sort_by_key(|schedule| schedule.admission.id);
            schedules.truncate(request.limit);
            Ok(CronCatalogPage {
                schedules,
                covers_undeclared: false,
            })
        })
    }
    /// 这一代次计划时刻最晚的 occurrence，`CronOverlap` 据此判断上一次是否结束。
    /// 默认实现按 `cron_occurrences` 翻到最后一页，内置后端各用一次倒序读取。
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
