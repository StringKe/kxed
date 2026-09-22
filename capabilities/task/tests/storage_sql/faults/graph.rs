use super::FaultStore;
use kxed_task::storage::{
    GraphAppendOutcome, GraphChildAdmission, GraphChildrenQuery, GraphDefinition,
    GraphMapCheckpoint, GraphProgress, GraphStore, StoredGraph, StoredGraphChild, TaskLease,
    TaskStoreError,
};
use kxed_task::TaskFuture;

impl GraphStore for FaultStore {
    fn open_graph(
        &self,
        root: TaskLease,
        definition: GraphDefinition,
    ) -> TaskFuture<'_, Result<Option<StoredGraph>, TaskStoreError>> {
        self.inner.open_graph(root, definition)
    }
    fn append_graph_child(
        &self,
        child: GraphChildAdmission,
    ) -> TaskFuture<'_, Result<GraphAppendOutcome, TaskStoreError>> {
        self.inner.append_graph_child(child)
    }
    fn seal_graph(
        &self,
        root: TaskLease,
        emitted: u32,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.seal_graph(root, emitted)
    }
    fn checkpoint_graph_map(
        &self,
        checkpoint: GraphMapCheckpoint,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.checkpoint_graph_map(checkpoint)
    }
    fn begin_graph_reduce(&self, root: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.begin_graph_reduce(root)
    }
    fn graph_progress(
        &self,
        root: TaskLease,
    ) -> TaskFuture<'_, Result<Option<GraphProgress>, TaskStoreError>> {
        self.inner.graph_progress(root)
    }
    fn graph_children(
        &self,
        query: GraphChildrenQuery,
    ) -> TaskFuture<'_, Result<Option<Vec<StoredGraphChild>>, TaskStoreError>> {
        self.inner.graph_children(query)
    }
}
