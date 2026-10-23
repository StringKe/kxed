use crate::{TaskFuture, TaskId, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::Actor;
use std::time::Duration;

mod error;
pub use crate::durable::envelope::ENVELOPE_FORMAT;
pub use error::TaskStoreError;

mod census;
pub use census::{DeadCount, NameCount, StatusCount};

mod control;
pub use control::{
    expiry_ms, ControlKind, ControlRow, MAINTENANCE_ROW, MAX_CONTROL_EXPIRY,
    MAX_CONTROL_NAME_BYTES, MAX_CONTROL_PAYLOAD_BYTES,
};

mod exclusive;
pub use exclusive::{Exclusive, ExclusivePolicy, MAX_EXCLUSIVE_KEY_BYTES};
mod followers;
mod foreign;
pub use foreign::{ForeignFormatRecord, MAX_FOREIGN_FORMAT_PAGE};

mod claim;
pub use claim::{lease_ms, ClaimedTasks, TaskClaim};
mod limits;
pub use limits::{ClaimLimit, TaskRate, MAX_GLOBAL_CONCURRENCY};
mod unique;
pub use unique::{Unique, UniqueKey, UniquePolicy, MAX_UNIQUE_KEY_BYTES};
mod progress;
pub use progress::BatchProgress;

mod record;
#[cfg(any(feature = "storage-sql", feature = "storage-redis"))]
pub(crate) use record::batch_witness;
use record::valid_name;
pub use record::{StoredTask, StoredTaskType, TaskAdmission, TaskLease, TaskSnapshot};
mod snapshot;
pub use snapshot::{Inspection, TaskCheckpoint, TaskLeaseSnapshot};

pub(crate) mod scope;
pub use scope::{TaskStoreLocality, TaskStoreScope};

mod cron;
pub use cron::{
    retention_ms, CronAdmission, CronAdvance, CronCatalog, CronDue, CronList, CronOccurrenceQuery,
    CronScan, CronStore, StoredCronOccurrence, StoredCronSchedule, MAX_CRON_SCAN_EXCLUDED,
};

mod dead;
pub use dead::{
    DeadLetterPosition, DeadLetterScan, DeadLetterStore, StoredDeadLetter, MAX_DEAD_LETTER_PAGE,
};

mod graph;
pub use graph::{
    GraphAppendOutcome, GraphChildAdmission, GraphChildBatch, GraphChildEntry, GraphChildrenQuery,
    GraphDefinition, GraphMapCheckpoint, GraphPhase, GraphProgress, GraphStore, StoredGraph,
    StoredGraphChild, GRAPH_APPEND_BATCH, GRAPH_APPEND_BATCH_BYTES,
};

#[cfg(any(feature = "storage-sql", feature = "storage-redis"))]
mod backend;
#[cfg(any(feature = "storage-sql", feature = "storage-redis"))]
mod connection_rules;

#[cfg(feature = "storage-sql")]
mod sql;
#[cfg(feature = "storage-sql")]
#[doc(hidden)]
pub use sql::within_one_transaction;
#[cfg(feature = "storage-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
pub use sql::{BeginWrite, SqlTaskStore, SqlTaskStoreConfig};

#[cfg(feature = "storage-redis")]
mod redis;
#[cfg(all(feature = "fuzz", feature = "storage-redis"))]
pub(crate) use redis::fuzz as redis_fuzz;
#[cfg(feature = "storage-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "storage-redis")))]
pub use redis::{RedisTaskStore, RedisTaskStoreConfig};

pub const MAX_STORED_TASK_BYTES: usize = 131_072;
pub const MAX_STORE_CLAIM_BATCH: usize = 64;
/// SQL 领取窗口的 8 个分支各绑定一次全部声明（每个 3 个参数），1024 个声明约 2.5 万个参数，
/// 低于 SQLite 32766 与 PostgreSQL/MySQL 65535 的单语句绑定上限。
pub const MAX_STORE_DECLARATIONS: usize = 1024;

/// 一次领取可能跨多个事务或脚本轮次，负载下累计耗时会超过调用方的 `control_timeout`，已写入的租约随整次领取作废。
/// 已领到租约且累计超过这个预算就交回调用方，dispatcher 拿到非空结果会立即再领。
#[cfg(any(feature = "storage-sql", feature = "storage-redis"))]
pub(crate) const RESUME_BUDGET: Duration = Duration::from_millis(250);

/// 实现方必须在存储端原子比较租约，失效 owner 不得延长租约或提交结果。
/// 审计操作者只取 `TaskAdmission.actor` 与方法参数：领取与批量提交在 spawn 中执行，读不到提交方的 `current_actor()`。
pub trait TaskStore: CronStore + GraphStore + DeadLetterStore {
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
    /// 在 `deadline` 前一次写入整批接纳，全成或全不成，返回的 id 与 `tasks` 同序（唯一键或幂等键命中已有记录时是那一条的 id）；
    /// 结论未知时返回 `CommitUnknown`，带第一条不带唯一键与幂等键的记录的 id（都带键时取第一条）。内置 SQL 存储用一个事务、Redis 存储用一次脚本；缺省实现返回 `UnsupportedBackend`。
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
    /// 返回 `ids` 中已不再未结束的任务：已结束、不存在或记录无法按当前格式读取。
    /// 结果等待者据此被唤醒后各自读取；默认实现逐条 `inspect`，后端可以改为一次批量读取。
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
    /// 本 namespace 内未结束记录按 (key, name, version) 分组的条数，只含条数大于 0 的组。
    fn name_census(&self) -> TaskFuture<'_, Result<Vec<NameCount>, TaskStoreError>>;
    /// 与 `name_census` 同一范围再按状态分组，供运维查询；Redis 存储要逐条读记录，启动普查不用它。
    fn status_census(&self) -> TaskFuture<'_, Result<Vec<StatusCount>, TaskStoreError>>;
    /// 与 `list_dead` 同一范围按声明计数，供运维查询；缺省实现逐页翻 `list_dead`，后端可以改为一次聚合。
    fn dead_census(&self) -> TaskFuture<'_, Result<Vec<DeadCount>, TaskStoreError>> {
        Box::pin(dead::count_pages(self))
    }
    /// 本 namespace 内未结束、输入非空且首字节不在 `readable` 里的记录，至多 `limit` 条；供运维列出与批量取消，
    /// 运行时不调用它。缺省实现返回 `UnsupportedBackend`。
    fn foreign_format_records(
        &self,
        _readable: &'static [u8],
        _limit: usize,
    ) -> TaskFuture<'_, Result<Vec<ForeignFormatRecord>, TaskStoreError>> {
        control::unsupported()
    }
    /// 本 namespace 内声明名为 `name` 的未结束记录（含输入），至多 `limit` 条；供启动扫描找出本 binary 认不出的在途记录，
    /// 运行时不调用它。缺省实现返回 `UnsupportedBackend`。
    #[doc(hidden)]
    fn unfinished_named(
        &self,
        _name: String,
        _limit: usize,
    ) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>> {
        control::unsupported()
    }
    /// 取消至多 `limit`（1 到 `MAX_STORE_CLAIM_BATCH`）条属于 `targets` 声明、状态为 Scheduled 或 Queued 且不是图 child 的记录，
    /// 写入与声明成对的结果；状态在写入时重新核对，已被领取的不动。返回取消的 id 与是否还有。缺省实现返回 `UnsupportedBackend`。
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
    #[cfg(feature = "storage-sql")]
    fn sql_store(&self) -> Option<SqlTaskStore> {
        None
    }
}
