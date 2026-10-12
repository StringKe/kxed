use crate::{TaskFuture, TaskHandle, TaskId, TaskSpec};
use std::fmt::{Debug, Formatter};
use std::sync::Arc;

mod error;
#[cfg(test)]
mod golden;
mod id;
pub(crate) mod identity;
/// 取消协议的词汇同时被 `runtime::cron` 与 `service` 使用，放在契约模块下让
/// 两侧共享同一份定义，而不是各自复制一遍状态枚举。
pub(crate) mod protocol;

pub use error::{
    CronControlError, CronLookupError, CronReadError, CronReconcileError, CronScheduleError,
    CronTriggerError,
};
pub use id::{
    CronOccurrenceCursor, CronOccurrenceId, CronScheduleId, ParseCronOccurrenceIdError,
    ParseCronScheduleIdError,
};

pub const MAX_CRON_OCCURRENCE_PAGE: usize = 32;
pub const MAX_CRON_SCHEDULE_PAGE: usize = 256;
/// 与 Task 名字上限相同：`App::cron` 以 Task 的名字为计划名，任何合法的 Task 名字都要能直接当计划名用。
pub const MAX_CRON_NAME_BYTES: usize = 256;

pub(crate) fn name_fits(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_CRON_NAME_BYTES
}

/// `TaskService::cron_schedules` 的一行：一条仍会触发的计划。`name` 只有 `declare_cron` 与 `App::cron` 建的命名计划才有。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CronScheduleInfo {
    pub id: CronScheduleId,
    pub name: Option<String>,
    pub expression: String,
    pub next_due: Option<std::time::SystemTime>,
}

/// `TaskService::cron_schedule_page` 的一行。`task` 是存储里的声明名字；`declared` 为假表示本 binary 已经没有这个声明，这条计划在这里不会触发。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CronScheduleRow {
    pub task: String,
    pub declared: bool,
    pub info: CronScheduleInfo,
}

/// 跨声明的一页计划，按 id 升序。`next` 只在后面还有时给出；
/// `undeclared_listed` 为假表示没有列遗留计划：持久模式下请求只要一个声明，或这个存储后端只能按声明枚举。
/// 显式内存模式的计划都有声明，没有遗留可列，这个字段恒为真，只要一个声明时也是。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CronSchedulePage {
    pub rows: Vec<CronScheduleRow>,
    pub next: Option<CronScheduleId>,
    pub undeclared_listed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CronCancelOutcome {
    Cancelled,
    AlreadyCancelled,
    /// handle 绑定的旧代次已被同 id 的新代次取代，本次没有取消任何记录，计划仍在触发；需重新 `lookup_schedule` 取得当前 handle。
    Superseded,
}

pub struct CronOccurrence<T: TaskSpec> {
    occurrence_id: CronOccurrenceId,
    task_id: TaskId,
    handle: TaskHandle<T>,
}

impl<T: TaskSpec> CronOccurrence<T> {
    pub(crate) fn new(occurrence_id: CronOccurrenceId, handle: TaskHandle<T>) -> Self {
        Self {
            occurrence_id,
            task_id: handle.id(),
            handle,
        }
    }

    pub const fn occurrence_id(&self) -> CronOccurrenceId {
        self.occurrence_id
    }

    pub const fn task_id(&self) -> TaskId {
        self.task_id
    }

    pub fn handle(&self) -> &TaskHandle<T> {
        &self.handle
    }

    pub fn into_handle(self) -> TaskHandle<T> {
        self.handle
    }
}

impl<T: TaskSpec> Clone for CronOccurrence<T> {
    fn clone(&self) -> Self {
        Self {
            occurrence_id: self.occurrence_id,
            task_id: self.task_id,
            handle: self.handle.clone(),
        }
    }
}

pub struct CronHandle<T: TaskSpec> {
    id: CronScheduleId,
    control: Arc<dyn CronControl<T>>,
}

impl<T: TaskSpec> CronHandle<T> {
    pub(crate) fn new(id: CronScheduleId, control: Arc<dyn CronControl<T>>) -> Self {
        Self { id, control }
    }

    pub const fn id(&self) -> CronScheduleId {
        self.id
    }

    pub async fn cancel(&self) -> Result<CronCancelOutcome, CronControlError> {
        self.control.cancel().await
    }

    pub async fn occurrences(
        &self,
        cursor: CronOccurrenceCursor,
        limit: usize,
    ) -> Result<Vec<CronOccurrence<T>>, CronReadError> {
        self.control.occurrences(cursor, limit).await
    }
}

impl<T: TaskSpec> Clone for CronHandle<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            control: self.control.clone(),
        }
    }
}

impl<T: TaskSpec> Debug for CronHandle<T> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CronHandle")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

pub(crate) trait CronControl<T: TaskSpec>: Send + Sync + 'static {
    fn cancel(&self) -> TaskFuture<'_, Result<CronCancelOutcome, CronControlError>>;
    fn occurrences(
        &self,
        cursor: CronOccurrenceCursor,
        limit: usize,
    ) -> TaskFuture<'_, Result<Vec<CronOccurrence<T>>, CronReadError>>;
}
