use super::{
    StoredTask, StoredTaskType, TaskAdmission, TaskLease, TaskStoreError, MAX_STORED_TASK_BYTES,
    MAX_STORE_CLAIM_BATCH,
};
use crate::task::{ChildKey, TaskFuture, TaskMode, MIN_ENCODED_RESULT_BYTES};
use bytes::Bytes;
use std::collections::HashSet;

/// 单次 `append_graph_children` 最多携带的子任务数。
pub const GRAPH_APPEND_BATCH: usize = 64;
/// 单批输入与 key 的字节上限，使一条 SQL 语句或一次 Lua 调用的参数保持有界。
pub const GRAPH_APPEND_BATCH_BYTES: usize = 1_048_576;

/// Map 或 MapReduce 图任务的静态配额与子任务规格定义。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphDefinition {
    pub mode: TaskMode,
    pub child_type: StoredTaskType,
    pub child_result_bytes: usize,
    pub max_children: u32,
    pub max_bytes: u64,
    pub max_in_flight: u32,
    pub reorder_window: u32,
    pub cancelled_child_result: Bytes,
}

impl GraphDefinition {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        if self.mode == TaskMode::Normal
            || !self.child_type.is_valid()
            || !(MIN_ENCODED_RESULT_BYTES..=MAX_STORED_TASK_BYTES)
                .contains(&self.child_result_bytes)
            || self.max_children == 0
            || self.max_bytes == 0
            || self.max_bytes > i64::MAX as u64
            || self.max_in_flight == 0
            || self.max_in_flight > self.max_children
            || self.reorder_window < self.max_in_flight
            || self.reorder_window > self.max_children
            || self.cancelled_child_result.is_empty()
            || self.cancelled_child_result.len() > self.child_result_bytes
        {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(())
    }
}

/// 图任务的协调阶段。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphPhase {
    Mapping,
    Waiting,
    Reducing,
}

/// 存储中的图任务协调状态快照。
#[derive(Clone)]
pub struct StoredGraph {
    pub definition: GraphDefinition,
    pub phase: GraphPhase,
    pub sealed: bool,
    pub emitted: u32,
    pub reserved_bytes: u64,
    pub mapper_state: Option<Bytes>,
}

/// 图状态与已进入终态的子任务计数。
pub struct GraphProgress {
    pub graph: StoredGraph,
    pub terminal_children: u32,
}

/// 单条图子任务接纳请求。
#[derive(Clone)]
pub struct GraphChildAdmission {
    pub root: TaskLease,
    pub ordinal: u32,
    pub key: ChildKey,
    pub task: TaskAdmission,
}

impl GraphChildAdmission {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        self.task.validate()?;
        if self.task.idempotency.is_some() || self.task.id == self.root.id {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(())
    }
}

/// 批量追加中的单条图子任务条目。
#[derive(Clone)]
pub struct GraphChildEntry {
    pub ordinal: u32,
    pub key: ChildKey,
    pub task: TaskAdmission,
}

/// 同一 root 下 ordinal 连续递增的一批子任务，存储端整批提交或整批拒绝。
#[derive(Clone)]
pub struct GraphChildBatch {
    pub root: TaskLease,
    pub children: Vec<GraphChildEntry>,
}

impl GraphChildBatch {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        let first = self
            .children
            .first()
            .ok_or(TaskStoreError::InvalidRecord)?
            .ordinal;
        if self.children.len() > GRAPH_APPEND_BATCH {
            return Err(TaskStoreError::InvalidRecord);
        }
        let mut keys = HashSet::with_capacity(self.children.len());
        let mut ids = HashSet::with_capacity(self.children.len());
        let mut bytes = 0_usize;
        for (offset, child) in (0_u32..).zip(&self.children) {
            child.task.validate()?;
            if child.task.idempotency.is_some()
                || child.task.id == self.root.id
                || first.checked_add(offset) != Some(child.ordinal)
                || !keys.insert(&child.key)
                || !ids.insert(child.task.id)
            {
                return Err(TaskStoreError::InvalidRecord);
            }
            bytes += child.task.input.len() + child.key.as_str().len();
        }
        // 单条子任务仅受自身接纳上限约束，批量字节上限仅在多条子任务同批追加时生效。
        if self.children.len() > 1 && bytes > GRAPH_APPEND_BATCH_BYTES {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(())
    }
}

impl From<GraphChildAdmission> for GraphChildBatch {
    fn from(child: GraphChildAdmission) -> Self {
        Self {
            root: child.root,
            children: vec![GraphChildEntry {
                ordinal: child.ordinal,
                key: child.key,
                task: child.task,
            }],
        }
    }
}

/// 追加图子任务的存储端判定结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphAppendOutcome {
    Inserted,
    Existing,
    Fenced,
    Capacity,
    Sealed,
}

/// map 阶段结束封口后的 mapper 状态检查点。
#[derive(Clone)]
pub struct GraphMapCheckpoint {
    pub root: TaskLease,
    pub emitted: u32,
    pub mapper_state: Option<Bytes>,
}

impl GraphMapCheckpoint {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        if self
            .mapper_state
            .as_ref()
            .is_some_and(|state| state.len() > MAX_STORED_TASK_BYTES)
        {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(())
    }
}

/// 按序号升序分页读取图子任务的查询参数。
#[derive(Clone, Copy)]
pub struct GraphChildrenQuery {
    pub root: TaskLease,
    pub after: Option<u32>,
    pub limit: usize,
}

impl GraphChildrenQuery {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        if !(1..=MAX_STORE_CLAIM_BATCH).contains(&self.limit) {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(())
    }
}

/// 图子任务的序号、业务键与存储记录。
pub struct StoredGraphChild {
    pub ordinal: u32,
    pub key: ChildKey,
    pub task: StoredTask,
}

/// 图任务存储契约：map 重放只可复用同内容子任务，所有检查点与阶段迁移均受 root 租约围栏约束。
pub trait GraphStore: Send + Sync + 'static {
    fn open_graph(
        &self,
        root: TaskLease,
        definition: GraphDefinition,
    ) -> TaskFuture<'_, Result<Option<StoredGraph>, TaskStoreError>>;
    fn append_graph_child(
        &self,
        child: GraphChildAdmission,
    ) -> TaskFuture<'_, Result<GraphAppendOutcome, TaskStoreError>>;
    /// 整批均为相同重放时返回 `Existing`，至少新写入一条时返回 `Inserted`；返回 `Fenced`、`Capacity`、`Sealed` 或错误时整批均不落库。
    fn append_graph_children(
        &self,
        batch: GraphChildBatch,
    ) -> TaskFuture<'_, Result<GraphAppendOutcome, TaskStoreError>>;
    fn seal_graph(
        &self,
        root: TaskLease,
        emitted: u32,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>>;
    /// `Ok(false)` 仅表示 root 租约失效；未 seal 或 mapper 状态与模式不符返回 `InvalidRecord`，`emitted` 或重放状态不一致返回 `IdempotencyConflict`。
    fn checkpoint_graph_map(
        &self,
        checkpoint: GraphMapCheckpoint,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>>;
    /// `Ok(false)` 只表示 root 租约已失效；非 MapReduce、仍在 map 阶段或仍有未结束 child 都是 `InvalidRecord`。
    fn begin_graph_reduce(&self, root: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>>;
    fn graph_progress(
        &self,
        root: TaskLease,
    ) -> TaskFuture<'_, Result<Option<GraphProgress>, TaskStoreError>>;
    fn graph_children(
        &self,
        query: GraphChildrenQuery,
    ) -> TaskFuture<'_, Result<Option<Vec<StoredGraphChild>>, TaskStoreError>>;
    /// 按 root id 读一批 child 的进度，不需要 root 租约；记录不存在或不是图 root 时返回 `None`。缺省实现不支持。
    fn batch_progress(
        &self,
        _root: crate::task::TaskId,
    ) -> TaskFuture<'_, Result<Option<super::BatchProgress>, TaskStoreError>> {
        Box::pin(std::future::ready(Err(TaskStoreError::UnsupportedBackend)))
    }
}
