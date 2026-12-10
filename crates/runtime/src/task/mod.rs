mod capacity;
mod codec;
mod commands;
mod context;
mod contract;
mod cron;
mod ctx;
mod durable;
mod entry;
mod error;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod graph;
mod handle;
mod host;
mod idempotency;
mod metrics;
mod middleware;
mod mode;
mod options;
mod outcome;
mod output_error;
mod registration;
mod registry;
mod result_store;
mod runtime;
mod sealed;
mod service;
mod settings;
mod status;
pub mod storage;
mod submit;
mod sync;
mod task_id;
mod task_plugin;
#[cfg(feature = "testing")]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub mod testing;
mod trigger;

#[doc(hidden)]
pub use commands::{command_service, maintenance_service};
pub use context::{CancellationToken, MapCtx, ReduceCtx, TaskCtx, TaskOrigin};
pub use contract::{ChildOutcomeOf, MapReduceTask, MapTask, NormalTask, TaskFuture, TaskSpec};
#[cfg(feature = "fabric")]
pub use cron::FabricCronPlacement;
pub use cron::{
    effective_cron_generation, record_build_generation, CronCancelOutcome, CronControlError,
    CronDeclarations, CronEntryBuilder, CronHandle, CronLookupError, CronOccurrence,
    CronOccurrenceCursor, CronOccurrenceId, CronReadError, CronReconcileError, CronRegistrar,
    CronScheduleError, CronScheduleId, CronScheduleInfo, CronSchedulePage, CronScheduleRow,
    CronTriggerError, ParseCronOccurrenceIdError, ParseCronScheduleIdError, MAX_CRON_NAME_BYTES,
    MAX_CRON_OCCURRENCE_PAGE, MAX_CRON_SCHEDULE_PAGE,
};
pub use ctx::{AppCtxTasks, IntoCronScheduleId, IntoTaskId};
pub use error::{
    MapEmitError, ResultReadError, TaskControlError, TaskLookupError, TaskStatusError,
    TaskSubmitError, TriggerError,
};
pub use handle::{TaskHandle, TaskResult};
pub use host::{
    decode_remote_reply, InstalledTaskAdapter, LocalTaskAdapter, RemoteExecuteError,
    RemoteExecuteFuture, RemoteExecuteReply, RemoteExecuteRequest, RemoteRejection, TaskRoute,
    TaskRouteAdapter, ACTOR_ENVELOPE_OVERHEAD, MAX_REMOTE_ENCODED_BYTES, MAX_TASK_INPUT_BYTES,
    MAX_TASK_RESULT_BYTES, REPLY_ENVELOPE_OVERHEAD, REQUEST_ENVELOPE_OVERHEAD,
};
pub use host::{
    CronAnnounceFuture, CronHandoffError, CronHandoffFuture, CronOwnership, CronPlacement,
    CronRound, CronRoundFuture, LocalCronPlacement,
};
pub use host::{
    InstalledTaskControlAdapter, LocalTaskControlAdapter, TaskControlAdapter, TaskControlFanout,
    TaskControlFuture, TaskControlOperation, TaskControlReply, TaskControlUnreachable,
    TaskOwnerTag,
};
pub use kxed_macros::task;
pub use middleware::{TaskMiddleware, TaskNext};
pub use mode::TaskMode;
pub(crate) use options::TaskOptions;
pub use options::{
    IdempotencyKey, RetryPolicy, TaskOptionsError, TaskPriority, DEFAULT_TASK_INPUT_BYTES,
    DEFAULT_TASK_RESULT_BYTES, MAX_ATTEMPT_TIMEOUT, MAX_EXECUTION_TIMEOUT,
    MAX_IDEMPOTENCY_KEY_BYTES, MAX_RETRY_ATTEMPTS, MAX_RETRY_BACKOFF, MIN_ENCODED_RESULT_BYTES,
};
pub use outcome::{CancelOutcome, MapChildOutcome, MapReport, TaskFailure, TaskOutcome};
pub use output_error::TaskOutputError;
pub use registration::{
    validate_registry, RetentionWarnings, TaskRegistration, TaskRegistryError, Tasks,
};
pub use registry::TaskRegisterError;
pub use service::{
    DeadCensus, DeadLetter, DeadLetterCursor, DeadLetterFailure, DeadLetterPage, DeadLetterQuery,
    DeadLetterReplay, Maintenance, MaintenanceError, MaintenanceSnapshot,
    ParseDeadLetterCursorError, PendingCancelReport, QueueControlError, QueueState, TaskBacklog,
    TaskDrainStatus, TaskInfo, TaskService, TaskServiceError,
};
pub use settings::{
    QueueSettings, TaskSettingRule, TaskSettings, TaskSettingsError, DEFAULT_TASK_QUEUE,
    MAX_TASK_QUEUES, MAX_TASK_QUEUE_NAME_BYTES,
};
pub use status::TaskStatus;
#[cfg(feature = "task-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "task-sql")))]
pub use storage::TaskTables;
pub use storage::{
    BatchProgress, TaskRate, Unique, UniqueConflict, UniquePolicy, MAX_GLOBAL_CONCURRENCY,
    MAX_UNIQUE_KEY_BYTES, MAX_UNIQUE_PERIOD,
};
pub use storage::{Exclusive, ExclusivePolicy, MAX_DEAD_LETTER_PAGE, MAX_EXCLUSIVE_KEY_BYTES};
pub use submit::{IntoCronSchedule, Submit};
#[doc(hidden)]
pub use task_id::key_of;
pub use task_id::{ChildKey, TaskKeyError, MAX_TASK_KEY_BYTES};
pub use task_id::{ParseTaskIdError, TaskId};
pub use task_id::{
    TaskAffinity, AFFINITY_ENVELOPE_OVERHEAD, MAX_AFFINITY_KEY_BYTES, MAX_AFFINITY_NAMESPACE_BYTES,
};
pub use task_plugin::TaskPlugin;
pub use trigger::{
    AfterTrigger, AtTrigger, CronMisfire, CronOverlap, CronSchedule, InstanceTrigger,
};

#[doc(hidden)]
pub use contract::__TaskResult;
#[doc(hidden)]
pub use inventory as __inventory;
/// `#[task]` 展开成 `<path>::CallFailure`，facade 根路径有同名导出。
#[doc(hidden)]
pub use kxed_core::CallFailure;
#[doc(hidden)]
pub use kxed_core::{AppErr as __AppErr, WireShape as __WireShape, WireSurface as __WireSurface};
#[doc(hidden)]
pub use serde as __serde;
