use crate::task::{TaskFuture, TaskId, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::Actor;
use std::time::Duration;

mod error;
pub use crate::task::durable::envelope::ENVELOPE_FORMAT;
#[cfg(all(feature = "testing", any(feature = "task-sql", feature = "task-redis")))]
#[doc(hidden)]
pub use backend::reset_warn_throttle;
pub use error::TaskStoreError;

#[cfg(any(feature = "task-sql", kxed_loom))]
mod admit_gate;

mod census;
pub use census::{DeadCount, NameCount, StatusCount};
mod group_metrics;
#[doc(hidden)]
pub use group_metrics::GroupCommitMetrics;

mod control;
pub use control::{
    ControlKind, ControlRow, MAINTENANCE_ROW, MAX_CONTROL_EXPIRY, MAX_CONTROL_NAME_BYTES,
    MAX_CONTROL_PAYLOAD_BYTES, expiry_ms,
};

mod exclusive;
pub use exclusive::{Exclusive, ExclusivePolicy, MAX_EXCLUSIVE_KEY_BYTES};
mod followers;
mod foreign;
pub use foreign::{ForeignFormatRecord, MAX_FOREIGN_FORMAT_PAGE};

mod claim;
pub use claim::{ClaimedTasks, TaskClaim, lease_ms};
mod limits;
pub use limits::{ClaimLimit, MAX_GLOBAL_CONCURRENCY, TaskRate};
mod unique;
pub use unique::cancelled_result;
pub use unique::{
    MAX_UNIQUE_KEY_BYTES, MAX_UNIQUE_PERIOD, Unique, UniqueConflict, UniqueKey, UniquePolicy,
};
mod progress;
pub use progress::BatchProgress;

mod record;
#[cfg(any(feature = "task-sql", feature = "task-redis"))]
pub(crate) use record::batch_witness;
use record::valid_name;
pub use record::{StoredTask, StoredTaskType, TaskAdmission, TaskLease, TaskSnapshot};
mod snapshot;
pub use snapshot::{Inspection, TaskCheckpoint, TaskLeaseSnapshot};

pub(crate) mod scope;
pub use scope::{TaskStoreLocality, TaskStoreScope};

mod cron;
pub use cron::{
    CronAdmission, CronAdvance, CronCatalog, CronDue, CronList, CronOccurrenceQuery, CronScan,
    CronStore, MAX_CRON_SCAN_EXCLUDED, StoredCronOccurrence, StoredCronSchedule, retention_ms,
};

mod dead;
pub use dead::{
    DeadLetterPosition, DeadLetterScan, DeadLetterStore, MAX_DEAD_LETTER_PAGE, StoredDeadLetter,
};

mod graph;
pub use graph::{
    GRAPH_APPEND_BATCH, GRAPH_APPEND_BATCH_BYTES, GraphAppendOutcome, GraphChildAdmission,
    GraphChildBatch, GraphChildEntry, GraphChildrenQuery, GraphDefinition, GraphMapCheckpoint,
    GraphPhase, GraphProgress, GraphStore, StoredGraph, StoredGraphChild,
};

#[cfg(any(feature = "task-sql", feature = "task-redis"))]
mod backend;
mod connection_rules;
pub use connection_rules::validate_connection_fields;

#[cfg(feature = "task-sql")]
mod sql;
#[cfg(feature = "task-sql")]
#[doc(hidden)]
pub use sql::within_one_transaction;
#[cfg(feature = "task-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "task-sql")))]
pub use sql::{BeginWrite, SqlTaskStore, SqlTaskStoreConfig, TaskTables};

#[cfg(feature = "task-redis")]
mod redis;
#[cfg(all(feature = "fuzz", feature = "task-redis"))]
pub(crate) use redis::fuzz as redis_fuzz;
#[cfg(feature = "task-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "task-redis")))]
pub use redis::{RedisTaskStore, RedisTaskStoreConfig};

/// 单条存储任务的输入或结果字节上限（128 KiB）。
pub const MAX_STORED_TASK_BYTES: usize = 131_072;
/// 单次 `claim`、批量取消或终态清理的条数上限。
pub const MAX_STORE_CLAIM_BATCH: usize = 64;
/// SQL 领取窗口 8 个分支各自绑定全部声明（每项 3 个参数），1024 个声明约 2.5 万个参数，低于 SQLite 32766 与 PostgreSQL/MySQL 65535 的单语句绑定上限。
pub const MAX_STORE_DECLARATIONS: usize = 1024;

/// 单次领取可跨越多个事务或脚本轮次；已领到租约且累计耗时达到该预算时先行返回，避免超出调用方 `control_timeout` 导致已写入租约作废。
#[cfg(any(feature = "task-sql", feature = "task-redis"))]
pub(crate) const RESUME_BUDGET: Duration = Duration::from_millis(250);

/// 持久化任务存储后端契约。实现方必须在存储端原子比对租约围栏，防止失效 owner 续租或提交终态；审计操作者仅取自 `TaskAdmission.actor` 与方法参数。
pub trait TaskStore: CronStore + GraphStore + DeadLetterStore {
    /// 存储是否为无法跨进程或跨重启交接的进程内临时后端（如内存 SQLite）。
    fn is_ephemeral(&self) -> bool {
        false
    }

    fn admit(&self, task: TaskAdmission) -> TaskFuture<'_, Result<TaskId, TaskStoreError>>;
    /// 在 `deadline` 前完成接纳。到期时默认返回 `CommitUnknown`；实现方能确定写入尚未开始时应返回 `Overloaded`。
    fn admit_by(
        &self,
        task: TaskAdmission,
        deadline: tokio::time::Instant,
    ) -> TaskFuture<'_, Result<TaskId, TaskStoreError>> {
        let id = task.id;
        let admit = self.admit(task);
        Box::pin(async move {
            tokio::time::timeout_at(deadline, admit)
                .await
                .unwrap_or(Err(TaskStoreError::CommitUnknown(id)))
        })
    }
    /// 在 `deadline` 前原子写入整批接纳，返回与 `tasks` 同序的任务 ID（唯一键或幂等键命中存量记录时返回命中记录的 ID）；结论未知时返回携带见证任务 ID 的 `CommitUnknown`。
    #[doc(hidden)]
    fn admit_all(
        &self,
        _tasks: Vec<TaskAdmission>,
        _deadline: tokio::time::Instant,
    ) -> TaskFuture<'_, Result<Vec<TaskId>, TaskStoreError>> {
        control::unsupported()
    }
    fn get(&self, id: TaskId) -> TaskFuture<'_, Result<Option<StoredTask>, TaskStoreError>>;
    /// 终态记录过了 `expires` 但仍在宽限期内时返回 `Expired`，不得返回 `Absent`。
    fn inspect(&self, id: TaskId) -> TaskFuture<'_, Result<Inspection, TaskStoreError>>;
    /// 返回 `ids` 中已进入终态、不存在或无法按当前格式解码的任务 ID，供结果等待者唤醒后读取；默认实现逐条调用 `inspect`，后端可覆盖为批量查询。
    fn settled_among(
        &self,
        ids: Vec<TaskId>,
    ) -> TaskFuture<'_, Result<Vec<TaskId>, TaskStoreError>> {
        Box::pin(async move {
            let mut settled = Vec::new();
            for id in ids {
                match self.inspect(id).await {
                    Ok(Inspection::Found(snapshot)) if !snapshot.status.is_terminal() => {}
                    Ok(_) | Err(TaskStoreError::CorruptRecord) => settled.push(id),
                    Err(error) => return Err(error),
                }
            }
            Ok(settled)
        })
    }
    /// 剩余租期与 checkpoint 必须来自同一次存储快照；调用方从请求发出前开始计时。
    fn observe_lease(
        &self,
        lease: TaskLease,
    ) -> TaskFuture<'_, Result<Option<TaskLeaseSnapshot>, TaskStoreError>>;
    fn claim(&self, request: TaskClaim) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>>;
    /// 与 `claim` 相同，另外带出部分返回时被打断的后续轮错误与持锁跳过。默认实现转发 `claim`，两者都不报告。
    fn claim_rounds(
        &self,
        request: TaskClaim,
    ) -> TaskFuture<'_, Result<ClaimedTasks, TaskStoreError>> {
        let claim = self.claim(request);
        Box::pin(async move {
            claim.await.map(|tasks| ClaimedTasks {
                tasks,
                ..ClaimedTasks::default()
            })
        })
    }
    fn renew(
        &self,
        lease: TaskLease,
        duration: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>>;
    fn checkpoint(
        &self,
        lease: TaskLease,
        checkpoint: TaskCheckpoint,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>>;
    fn finish(
        &self,
        lease: TaskLease,
        status: TaskStatus,
        result: Bytes,
        retention: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>>;
    /// 与 `finish` 相同，赢得结算时同时接纳 `.then`、`.catch` 与 `failed` 的后继；内置 SQL 与 Redis 存储原子写入，缺省实现先结算再逐条接纳，两步之间崩溃会丢后继。
    fn finish_with(
        &self,
        lease: TaskLease,
        status: TaskStatus,
        result: Bytes,
        retention: Duration,
        followers: Vec<TaskAdmission>,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        let settle = followers::finish_then_admit;
        Box::pin(settle(self, lease, status, result, retention, followers))
    }
    fn cancel(
        &self,
        id: TaskId,
        result: Bytes,
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<Option<TaskStatus>, TaskStoreError>>;
    /// 在 `deadline` 前完成取消。到期时默认返回 `CommitUnknown`；实现方能确定写入尚未开始时应返回 `Overloaded`。
    fn cancel_by(
        &self,
        id: TaskId,
        result: Bytes,
        retention: Duration,
        actor: Actor,
        deadline: tokio::time::Instant,
    ) -> TaskFuture<'_, Result<Option<TaskStatus>, TaskStoreError>> {
        let cancel = self.cancel(id, result, retention, actor);
        Box::pin(async move {
            tokio::time::timeout_at(deadline, cancel)
                .await
                .unwrap_or(Err(TaskStoreError::CommitUnknown(id)))
        })
    }
    fn release(&self, lease: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>>;
    /// 只删除 `expires + grace` 已到的终态记录；`expires` 与它之间的记录仍按 `Expired` 读出。
    fn prune(&self, limit: usize, grace: Duration) -> TaskFuture<'_, Result<u64, TaskStoreError>>;
    fn health(&self) -> TaskFuture<'_, Result<(), TaskStoreError>>;
    /// 在仍有效的租约下把记录的「无法解释」计数加一并返回新值；租约已失效返回 `None`。
    fn hold_unexplained(
        &self,
        lease: TaskLease,
    ) -> TaskFuture<'_, Result<Option<u32>, TaskStoreError>>;
    /// 存储时钟（unix 毫秒），只供时钟跳变观测；与 `CronStore::clock_unix_ms` 分开，观测不占 Cron 的调用与故障注入。
    fn clock(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>>;
    /// 设置领取与到期统计相对存储时钟的偏移量 `skew_ms`（租约、限额窗口与保留期仍按存储时钟计算）；仅供测试时钟层推进应用时间使用，默认实现忽略。
    #[doc(hidden)]
    fn set_due_skew_ms(&self, _skew_ms: i64) {}
    /// group commit 的逐批计时与通道占用，运行时把它登记进 `kxed_task_group_commit_*` 指标；没有 group commit 的存储返回 `None`。
    #[doc(hidden)]
    fn group_commit_metrics(&self) -> Option<std::sync::Arc<GroupCommitMetrics>> {
        None
    }
    /// 本 namespace 内未结束记录按 (key, name, version) 分组的条数，只含条数大于 0 的组。
    fn name_census(&self) -> TaskFuture<'_, Result<Vec<NameCount>, TaskStoreError>>;
    /// 与 `name_census` 同范围再按状态分组统计，供运维查询；`due` 仅对 `Scheduled` 统计 `due_unix_ms <= now` 的到期条数，其余状态为 0。
    fn status_census(&self) -> TaskFuture<'_, Result<Vec<StatusCount>, TaskStoreError>>;
    /// 与 `list_dead` 同一范围按声明计数，供运维查询；缺省实现逐页翻 `list_dead`，后端可以改为一次聚合。
    fn dead_census(&self) -> TaskFuture<'_, Result<Vec<DeadCount>, TaskStoreError>> {
        Box::pin(dead::count_pages(self))
    }
    /// 列出本命名空间内未结束、输入非空且首字节不在 `readable` 内的记录（至多 `limit` 条），供运维查询与批量取消；默认实现返回 `UnsupportedBackend`。
    fn foreign_format_records(
        &self,
        _readable: &'static [u8],
        _limit: usize,
    ) -> TaskFuture<'_, Result<Vec<ForeignFormatRecord>, TaskStoreError>> {
        control::unsupported()
    }
    /// 列出本命名空间内声明名为 `name` 的未结束记录（含输入，至多 `limit` 条），供启动扫描识别本地无匹配声明的在途记录；默认实现返回 `UnsupportedBackend`。
    #[doc(hidden)]
    fn unfinished_named(
        &self,
        _name: String,
        _limit: usize,
    ) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>> {
        control::unsupported()
    }
    /// 取消至多 `limit`（1..=`MAX_STORE_CLAIM_BATCH`）条属于 `targets`、处于 `Scheduled` 或 `Queued` 且非图子任务的记录并写入对应取消结果；返回已取消的任务 ID 列表与是否仍有剩余。
    fn cancel_pending(
        &self,
        _targets: Vec<(StoredTaskType, Bytes)>,
        _limit: usize,
        _retention: Duration,
        _actor: Actor,
    ) -> TaskFuture<'_, Result<(Vec<TaskId>, bool), TaskStoreError>> {
        control::unsupported()
    }
    /// 队列暂停、并发覆盖与维护状态的共享控制行，只返回未到期的；缺省实现没有共享控制面，返回空。
    fn control_rows(&self) -> TaskFuture<'_, Result<Vec<ControlRow>, TaskStoreError>> {
        Box::pin(std::future::ready(Ok(Vec::new())))
    }
    /// 写入或覆盖 `(kind, name)` 这一行；`expires_in` 按存储时钟换算成到期时刻，`None` 不过期。
    fn put_control(
        &self,
        _row: ControlRow,
        _expires_in: Option<Duration>,
    ) -> TaskFuture<'_, Result<(), TaskStoreError>> {
        control::unsupported()
    }
    fn delete_control(
        &self,
        _kind: ControlKind,
        _name: String,
    ) -> TaskFuture<'_, Result<(), TaskStoreError>> {
        control::unsupported()
    }
    /// 内置 SQL 存储返回自身，`submit(..).within(&txn)` 据此把接纳写进调用方事务；包装 SQL 存储的实现转发内层结果即可。
    #[cfg(feature = "task-sql")]
    fn sql_store(&self) -> Option<SqlTaskStore> {
        None
    }
}
