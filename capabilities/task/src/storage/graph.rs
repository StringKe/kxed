use super::{
    StoredTask, StoredTaskType, TaskAdmission, TaskLease, TaskStoreError, MAX_STORED_TASK_BYTES,
    MAX_STORE_CLAIM_BATCH,
};
use crate::{ChildKey, TaskFuture, TaskMode, MIN_ENCODED_RESULT_BYTES};
use bytes::Bytes;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphPhase {
    Mapping,
    Waiting,
    Reducing,
}

#[derive(Clone)]
pub struct StoredGraph {
    pub definition: GraphDefinition,
    pub phase: GraphPhase,
    pub sealed: bool,
    pub emitted: u32,
    pub reserved_bytes: u64,
    pub mapper_state: Option<Bytes>,
}

pub struct GraphProgress {
    pub graph: StoredGraph,
    pub terminal_children: u32,
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphAppendOutcome {
    Inserted,
    Existing,
    Fenced,
    Capacity,
    Sealed,
}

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

pub struct StoredGraphChild {
    pub ordinal: u32,
    pub key: ChildKey,
    pub task: StoredTask,
}

/// map 重放只能复用相同子任务，检查点和图变更必须受 root 租约约束。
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
    fn seal_graph(
        &self,
        root: TaskLease,
        emitted: u32,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>>;
    fn checkpoint_graph_map(
        &self,
        checkpoint: GraphMapCheckpoint,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>>;
    fn begin_graph_reduce(&self, root: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>>;
    fn graph_progress(
        &self,
        root: TaskLease,
    ) -> TaskFuture<'_, Result<Option<GraphProgress>, TaskStoreError>>;
    fn graph_children(
        &self,
        query: GraphChildrenQuery,
    ) -> TaskFuture<'_, Result<Option<Vec<StoredGraphChild>>, TaskStoreError>>;
}
