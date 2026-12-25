use crate::task::{TaskFuture, TaskHandle, TaskId, TaskSpec};
use std::fmt::{Debug, Formatter};
use std::sync::Arc;

mod dsl;
mod error;
#[cfg(test)]
mod golden;
mod id;
#[cfg(feature = "fabric")]
mod placement;
/// `runtime::cron` 与 `service` 共享的内部取消状态定义。
pub(crate) mod protocol;
pub(crate) mod schedule_id;

pub use dsl::{
    CronDeclarations, CronEntryBuilder, CronRegistrar, effective_cron_generation,
    record_build_generation,
};
pub use error::{
    CronControlError, CronLookupError, CronReadError, CronReconcileError, CronScheduleError,
    CronTriggerError,
};
pub use id::{
    CronOccurrenceCursor, CronOccurrenceId, CronScheduleId, ParseCronOccurrenceIdError,
    ParseCronScheduleIdError,
};
#[cfg(feature = "fabric")]
pub use placement::FabricCronPlacement;

pub const MAX_CRON_OCCURRENCE_PAGE: usize = 32;
pub const MAX_CRON_SCHEDULE_PAGE: usize = 256;
/// Cron 命名计划的名称字节上限，与任务声明名上限一致以支持 `App::cron` 直接复用任务名。
pub const MAX_CRON_NAME_BYTES: usize = 256;

pub(crate) fn name_fits(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_CRON_NAME_BYTES
}

/// 单条活跃 Cron 计划的摘要信息；`name` 仅对 `declare_cron` 与 `App::cron` 注册的命名计划非空。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CronScheduleInfo {
    pub id: CronScheduleId,
    pub name: Option<String>,
    pub label: Option<String>,
    pub description: Option<String>,
    pub expression: String,
    pub next_due: Option<std::time::SystemTime>,
    pub paused: bool,
}

/// `TaskService::cron_schedule_page` 返回的单行记录；`declared` 为 `false` 表示当前二进制未注册该声明。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CronScheduleRow {
    pub task: String,
    pub declared: bool,
    pub info: CronScheduleInfo,
}

/// 按 `CronScheduleId` 升序排列的跨声明计划分页结果；后续仍有记录时 `next` 非空。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CronSchedulePage {
    pub rows: Vec<CronScheduleRow>,
    pub next: Option<CronScheduleId>,
}

/// 取消 Cron 计划的执行结局。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CronCancelOutcome {
    Cancelled,
    AlreadyCancelled,
    /// 当前句柄绑定的代次已被同 ID 的更高代次取代，计划仍在按新代次触发；需调用 `lookup_cron` 获取最新句柄。
    Superseded,
}

/// Cron 计划单次触发产生的任务实例关联信息。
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

/// 已登记 Cron 计划的类型化控制句柄，支持取消计划与分页回查最近触发记录。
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

#[cfg(test)]
mod property_tests {
    use super::*;
    use crate::task::{CronSchedule, DeadLetterCursor};
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn proptest_config_value_parsers_round_trip_without_panic(
            text in "[ -~]{0,96}",
        ) {
            if let Ok(id) = text.parse::<TaskId>() {
                prop_assert_eq!(id.to_string(), text.to_ascii_lowercase());
            }
            if let Ok(id) = text.parse::<CronScheduleId>() {
                prop_assert_eq!(id.to_string(), text.to_ascii_lowercase());
            }
            if let Ok(id) = text.parse::<CronOccurrenceId>() {
                prop_assert_eq!(id.to_string().parse::<CronOccurrenceId>().ok(), Some(id));
            }
            if let Ok(cursor) = text.parse::<DeadLetterCursor>() {
                prop_assert_eq!(cursor.to_string().parse::<DeadLetterCursor>().ok(), Some(cursor));
            }
            if let Ok(schedule) = CronSchedule::parse(text.as_str()) {
                prop_assert_eq!(
                    CronSchedule::parse(schedule.as_str()).ok(),
                    Some(schedule.clone())
                );
                prop_assert!(CronSchedule::parse_normalized(schedule.normalized()).is_ok());
            }
        }
    }
}
