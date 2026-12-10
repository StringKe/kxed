//! Task 与 Cron 能力：`ctx.submit(task)` 返回 `Submit`，`.await` 失败为 `TaskSubmitError`；`TaskHandle::output` 失败为 `TaskOutputError`，`TaskService` 的查询与控制返回 `TaskLookupError`、`TaskControlError`。

pub use crate::position::{task_cancel, task_status, TaskRefInput, TaskView, TaskViewFailure};
pub use kxed_runtime::task::storage;
#[cfg(feature = "task-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "task-sql")))]
pub use kxed_runtime::task::TaskTables;
pub use kxed_runtime::task::{AfterTrigger, AtTrigger, InstanceTrigger, TriggerError};
pub use kxed_runtime::task::{
    AppCtxTasks, CancellationToken, ChildKey, ChildOutcomeOf, IntoCronScheduleId, IntoTaskId,
    MapChildOutcome, MapCtx, MapEmitError, MapReduceTask, MapReport, MapTask, NormalTask,
    ReduceCtx, TaskCtx, TaskFuture, TaskMiddleware, TaskMode, TaskNext, TaskOrigin, TaskSpec,
};
pub use kxed_runtime::task::{BatchProgress, TaskRate, Unique, UniqueConflict, UniquePolicy};
pub use kxed_runtime::task::{
    CancelOutcome, DeadCensus, DeadLetter, DeadLetterCursor, DeadLetterFailure, DeadLetterPage,
    DeadLetterQuery, DeadLetterReplay, ParseDeadLetterCursorError, ParseTaskIdError,
    PendingCancelReport, ResultReadError, Submit, TaskBacklog, TaskControlError, TaskFailure,
    TaskHandle, TaskId, TaskInfo, TaskKeyError, TaskLookupError, TaskOutcome, TaskOutputError,
    TaskResult, TaskService, TaskStatus, TaskStatusError, TaskSubmitError,
};
pub use kxed_runtime::task::{
    CronCancelOutcome, CronControlError, CronHandle, CronLookupError, CronMisfire, CronOccurrence,
    CronOccurrenceCursor, CronOccurrenceId, CronOverlap, CronReadError, CronReconcileError,
    CronSchedule, CronScheduleError, CronScheduleId, CronScheduleInfo, CronSchedulePage,
    CronScheduleRow, CronTriggerError, IntoCronSchedule, ParseCronOccurrenceIdError,
    ParseCronScheduleIdError,
};
pub use kxed_runtime::task::{
    Exclusive, ExclusivePolicy, IdempotencyKey, QueueControlError, QueueState, RetentionWarnings,
    RetryPolicy, TaskAffinity, TaskOptionsError, TaskPriority,
};
