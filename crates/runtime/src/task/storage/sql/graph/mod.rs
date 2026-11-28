use super::{SqlTaskStore, TaskLease, TaskStoreError};
use crate::task::storage::{
    GraphAppendOutcome, GraphChildAdmission, GraphChildBatch, GraphChildrenQuery, GraphDefinition,
    GraphMapCheckpoint, GraphPhase, GraphProgress, GraphStore, StoredGraph, StoredGraphChild,
};
use crate::task::TaskFuture;

mod admission;
pub(super) mod blocked;
pub(super) mod candidates;
pub(super) mod claim;
mod cleanup;
pub(super) mod frontier;
mod health;
mod lifecycle;
pub(super) mod links;
mod open;
mod read;
mod record;
mod retention;
pub(super) mod schema;
mod settlement;
mod stats;
mod summaries;
mod transaction;

const GRAPHS: &str = "kxed_task_graphs";
const CHILDREN: &str = "kxed_task_graph_children";

impl GraphStore for SqlTaskStore {
    fn open_graph(
        &self,
        root: TaskLease,
        definition: GraphDefinition,
    ) -> TaskFuture<'_, Result<Option<StoredGraph>, TaskStoreError>> {
        Box::pin(self.open_graph_record(root, definition))
    }

    fn append_graph_child(
        &self,
        child: GraphChildAdmission,
    ) -> TaskFuture<'_, Result<GraphAppendOutcome, TaskStoreError>> {
        Box::pin(self.append_graph_children_record(child.into()))
    }

    fn append_graph_children(
        &self,
        batch: GraphChildBatch,
    ) -> TaskFuture<'_, Result<GraphAppendOutcome, TaskStoreError>> {
        Box::pin(self.append_graph_children_record(batch))
    }

    fn seal_graph(
        &self,
        root: TaskLease,
        emitted: u32,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.seal_graph_record(root, emitted))
    }

    fn checkpoint_graph_map(
        &self,
        checkpoint: GraphMapCheckpoint,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.checkpoint_graph_map_record(checkpoint))
    }

    fn begin_graph_reduce(&self, root: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.begin_graph_reduce_record(root))
    }

    fn graph_progress(
        &self,
        root: TaskLease,
    ) -> TaskFuture<'_, Result<Option<GraphProgress>, TaskStoreError>> {
        Box::pin(self.read_graph_progress(root))
    }

    fn batch_progress(
        &self,
        root: crate::task::TaskId,
    ) -> TaskFuture<'_, Result<Option<crate::task::storage::BatchProgress>, TaskStoreError>> {
        Box::pin(self.read_batch_progress(root))
    }

    fn graph_children(
        &self,
        query: GraphChildrenQuery,
    ) -> TaskFuture<'_, Result<Option<Vec<StoredGraphChild>>, TaskStoreError>> {
        Box::pin(self.read_graph_children(query))
    }
}
