use crate::{TaskFuture, TaskId, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::Actor;
use std::time::Duration;

mod cron;
pub use cron::{
    retention_millis, CronAdmission, CronAdvance, CronDue, CronOccurrenceQuery, CronScan,
    CronStore, StoredCronOccurrence, StoredCronSchedule, MAX_CRON_SCAN_EXCLUDED,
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
pub use sql::{SqlTaskStore, SqlTaskStoreConfig};

#[cfg(feature = "storage-redis")]
mod redis;
#[cfg(feature = "storage-redis")]
pub use redis::{RedisTaskStore, RedisTaskStoreConfig};

pub const MAX_STORED_TASK_BYTES: usize = 131_072;
pub const MAX_STORE_CLAIM_BATCH: usize = 64;
/// SQL 领取窗口的 6 个状态分支各绑定一次全部声明（每个 3 个参数），1024 个声明约 1.9 万个参数，
/// 低于 SQLite 32766 与 PostgreSQL/MySQL 65535 的单语句绑定上限。
pub const MAX_STORE_DECLARATIONS: usize = 1024;

/// 一次领取可能跨多个事务或脚本轮次，负载下累计耗时会超过调用方的 `control_deadline`，已写入的租约随整次领取作废。
/// 已领到租约且累计超过这个预算就交回调用方，dispatcher 拿到非空结果会立即再领。
#[cfg(any(feature = "storage-sql", feature = "storage-redis"))]
pub(crate) const RESUME_BUDGET: Duration = Duration::from_millis(250);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredTaskType {
    pub kind: u16,
    pub identity: String,
    pub version: u32,
}

impl StoredTaskType {
    fn is_valid(&self) -> bool {
        self.kind > 31
            && self.version > 0
            && !self.identity.is_empty()
            && self.identity.len() <= 256
            && self.identity.is_ascii()
            && !self
                .identity
                .bytes()
                .any(|byte| byte == 0 || byte.is_ascii_whitespace())
    }
}

#[derive(Clone)]
pub struct TaskAdmission {
    pub id: TaskId,
    pub task_type: StoredTaskType,
    pub input: Bytes,
    /// `scheduled` 为 false 时存储写入它与存储时钟的较小者：接纳方按本机时钟唤醒领取，领取按存储时钟判断到期。
    pub due_unix_millis: i64,
    pub scheduled: bool,
    pub idempotency: Option<[u8; 32]>,
    pub fingerprint: [u8; 32],
    pub actor: Actor,
}

impl TaskAdmission {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        if !self.task_type.is_valid() || self.input.len() > MAX_STORED_TASK_BYTES {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TaskLease {
    pub id: TaskId,
    pub incarnation: [u8; 16],
    pub owner: [u8; 16],
    pub generation: u64,
}

#[derive(Clone)]
pub struct StoredTask {
    pub admission: TaskAdmission,
    pub status: TaskStatus,
    pub result: Option<Bytes>,
    pub lease: Option<TaskLease>,
}

/// 一次领取可能由多轮各自提交的存储操作组成，前几轮写入的租约必须交给调用方执行。
#[derive(Clone)]
pub struct ClaimedTasks {
    pub tasks: Vec<StoredTask>,
    /// 已领到部分租约后打断后续轮次的错误；领取照常返回已领到的部分，调用方据此计数。
    pub interrupted: Option<TaskStoreError>,
}

#[derive(Clone)]
pub struct TaskSnapshot {
    pub task_type: StoredTaskType,
    pub status: TaskStatus,
    pub result: Option<Bytes>,
    pub lease: Option<TaskLease>,
}

#[derive(Clone)]
pub struct TaskCheckpoint {
    pub input: Bytes,
    pub due_unix_millis: i64,
    pub status: TaskStatus,
    /// 写入方的 attempt。迟到的旧写入可能在更新的检查点之后才到达存储，后端可在同一租约内拒绝 attempt 倒退的写入；
    /// 读回的快照不还原它，为 0，attempt 以 `input` 为准。
    pub attempt: u32,
    /// 同一租约内按发起顺序递增的写序号，重发同一检查点时不变。同一 attempt 的 begin 与 interrupt 无法靠 attempt 区分先后，
    /// 后端可在同一租约内拒绝序号倒退的写入；读回的快照为 0。
    pub sequence: u64,
}

#[derive(Clone)]
pub struct TaskLeaseSnapshot {
    pub remaining: Duration,
    pub task_type: StoredTaskType,
    pub checkpoint: TaskCheckpoint,
}

#[derive(Clone)]
pub struct TaskClaim {
    pub owner: [u8; 16],
    pub declarations: Vec<StoredTaskType>,
    pub limit: usize,
    pub lease_for: Duration,
}

impl TaskClaim {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        if !(1..=MAX_STORE_CLAIM_BATCH).contains(&self.limit)
            || self.declarations.is_empty()
            || self.declarations.len() > MAX_STORE_DECLARATIONS
            || self
                .declarations
                .iter()
                .any(|declaration| !declaration.is_valid())
        {
            return Err(TaskStoreError::InvalidRecord);
        }
        lease_millis(self.lease_for).map(drop)
    }
}

/// `claim` 与 `renew` 的租期规则：1ms..=24h，按毫秒取整；自定义 `TaskStore` 用它保持与内置后端一致。
pub fn lease_millis(duration: Duration) -> Result<i64, TaskStoreError> {
    let millis = i64::try_from(duration.as_millis()).map_err(|_| TaskStoreError::InvalidRecord)?;
    if !(1..=86_400_000).contains(&millis) {
        return Err(TaskStoreError::InvalidRecord);
    }
    Ok(millis)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskStoreError {
    #[error("task storage database backend is unsupported")]
    UnsupportedBackend,
    #[error("task storage is unavailable")]
    Unavailable,
    /// 写入队列已满，或排队写入在开始执行前就到期：确定没有写入，可以重试；与存储故障的 `Unavailable` 分开统计。
    #[error("task storage write queue is overloaded and the write was not applied")]
    Overloaded,
    #[error("task storage commit outcome is unknown for {0}")]
    CommitUnknown(TaskId),
    #[error("Cron storage commit outcome is unknown for {0}")]
    CronCommitUnknown(crate::CronScheduleId),
    #[error("task storage record is invalid")]
    InvalidRecord,
    #[error("task storage record format is unsupported or corrupt")]
    CorruptRecord,
    #[error("task idempotency key conflicts with an existing admission")]
    IdempotencyConflict,
    #[error("task storage schema does not match the configured audit columns")]
    SchemaMismatch,
    /// 内容指出违规的连接配置字段与要求，不含配置值，避免连接串里的凭据进入错误文本。
    #[error("task storage configuration is invalid: {0}")]
    InvalidConfig(&'static str),
    #[error("task storage backend is misconfigured: {0}")]
    BackendMisconfigured(&'static str),
}

/// 实现方必须在存储端原子比较租约，失效 owner 不得延长租约或提交结果。
/// 审计操作者只取 `TaskAdmission.actor` 与方法参数：领取与批量提交在 spawn 中执行，读不到提交方的 `current_actor()`。
pub trait TaskStore: CronStore + GraphStore {
    fn admit(&self, task: TaskAdmission) -> TaskFuture<'_, Result<TaskId, TaskStoreError>>;
    /// 在 `deadline` 前完成接纳。到期时默认返回 `CommitUnknown`；实现方能确定写入尚未开始时应返回 `Overloaded`。
    fn admit_within(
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
    fn get(&self, id: TaskId) -> TaskFuture<'_, Result<Option<StoredTask>, TaskStoreError>>;
    fn inspect(&self, id: TaskId) -> TaskFuture<'_, Result<Option<TaskSnapshot>, TaskStoreError>>;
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
                    Ok(Some(snapshot)) if !snapshot.status.is_terminal() => {}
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
    /// 与 `claim` 相同，另外带出部分返回时被打断的后续轮错误。默认实现转发 `claim`，不报告打断。
    fn claim_rounds(
        &self,
        request: TaskClaim,
    ) -> TaskFuture<'_, Result<ClaimedTasks, TaskStoreError>> {
        let claim = self.claim(request);
        Box::pin(async move {
            claim.await.map(|tasks| ClaimedTasks {
                tasks,
                interrupted: None,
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
    fn cancel(
        &self,
        id: TaskId,
        result: Bytes,
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<Option<TaskStatus>, TaskStoreError>>;
    /// 在 `deadline` 前完成取消。到期时默认返回 `CommitUnknown`；实现方能确定写入尚未开始时应返回 `Overloaded`。
    fn cancel_within(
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
    fn prune(&self, limit: usize) -> TaskFuture<'_, Result<u64, TaskStoreError>>;
    fn health(&self) -> TaskFuture<'_, Result<(), TaskStoreError>>;
}
