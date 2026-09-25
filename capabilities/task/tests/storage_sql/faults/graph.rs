use super::FaultStore;
use kxed_task::storage::{
    GraphAppendOutcome, GraphChildAdmission, GraphChildBatch, GraphChildrenQuery, GraphDefinition,
    GraphMapCheckpoint, GraphProgress, GraphStore, StoredGraph, StoredGraphChild, TaskLease,
    TaskStoreError,
};
use kxed_task::TaskFuture;
use std::sync::atomic::Ordering;
use std::time::Duration;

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
        self.append_graph_children(child.into())
    }
    fn append_graph_children(
        &self,
        batch: GraphChildBatch,
    ) -> TaskFuture<'_, Result<GraphAppendOutcome, TaskStoreError>> {
        Box::pin(async move {
            let id = batch.root.id;
            self.graph_appends
                .lock()
                .unwrap()
                .push(batch.children.len());
            let outcome = self.inner.append_graph_children(batch).await?;
            let hold = self.hold_child_reply_millis.swap(0, Ordering::AcqRel);
            tokio::time::sleep(Duration::from_millis(hold)).await;
            if self.lose_child_reply.swap(false, Ordering::AcqRel) {
                return Err(TaskStoreError::CommitUnknown(id));
            }
            Ok(outcome)
        })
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
        Box::pin(async move {
            let id = checkpoint.root.id;
            let accepted = self.inner.checkpoint_graph_map(checkpoint).await?;
            if self.lose_map_checkpoint_reply.swap(false, Ordering::AcqRel) {
                return Err(TaskStoreError::CommitUnknown(id));
            }
            Ok(accepted)
        })
    }
    fn begin_graph_reduce(&self, root: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.begin_graph_reduce(root)
    }
    fn graph_progress(
        &self,
        root: TaskLease,
    ) -> TaskFuture<'_, Result<Option<GraphProgress>, TaskStoreError>> {
        Box::pin(async move {
            let progress = self.inner.graph_progress(root).await?;
            if progress
                .as_ref()
                .is_some_and(|progress| progress.terminal_children < progress.graph.emitted)
            {
                self.graph_pending_reads.fetch_add(1, Ordering::AcqRel);
            }
            Ok(progress)
        })
    }
    fn graph_children(
        &self,
        query: GraphChildrenQuery,
    ) -> TaskFuture<'_, Result<Option<Vec<StoredGraphChild>>, TaskStoreError>> {
        self.graph_reads
            .lock()
            .unwrap()
            .push((query.after, query.limit));
        self.inner.graph_children(query)
    }
}

mod batch;
mod cancel;
mod completion;
mod paging;

#[tokio::test]
async fn unknown_child_and_mapper_checkpoint_replies_are_retried_without_repeating_handlers() {
    use super::super::graph_service::support::{result, single_slot, Fold, Host};
    use super::super::support::DatabaseFixture;
    use kxed_task::{InstanceTrigger, TaskOptions, TaskOutcome};
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.lose_child_reply.store(true, Ordering::Release);
    store
        .lose_map_checkpoint_reply
        .store(true, Ordering::Release);
    let host = Host::new(store, 1, single_slot()).await;
    let task = host
        .service
        .submit(
            Fold::new(3),
            InstanceTrigger::Now,
            TaskOptions::new(512).unwrap(),
        )
        .await
        .unwrap();
    let outcome = result(&task).await;
    let TaskOutcome::Succeeded(summary) = outcome.as_ref() else {
        panic!("{outcome:?}")
    };
    assert_eq!(summary.offset, 110);
    assert_eq!(summary.children.len(), 3);
    assert_eq!(host.stages.maps.load(Ordering::Acquire), 1);
    assert_eq!(host.stages.reducers.load(Ordering::Acquire), 1);
    assert_eq!(host.children.finished.load(Ordering::Acquire), 3);
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn corrupt_finish_stops_normal_and_graph_dispatchers_without_a_retry_loop() {
    use super::super::graph_service::support::{single_slot, Fold, Host};
    use super::super::service_support::{until, Probe};
    use super::super::support::DatabaseFixture;
    use kxed_task::{InstanceTrigger, TaskControlError, TaskOptions, TaskSubmitError};
    for graph in [false, true] {
        let fixture = DatabaseFixture::new().await;
        let store = FaultStore::new(fixture.store.clone());
        store.corrupt_finish.store(true, Ordering::Release);
        let host = Host::new(store.clone(), 1, single_slot()).await;
        if graph {
            host.service
                .submit(
                    Fold::new(0),
                    InstanceTrigger::Now,
                    TaskOptions::new(512).unwrap(),
                )
                .await
                .unwrap();
        } else {
            host.service
                .submit(
                    Probe {
                        wait: false,
                        failures: 0,
                    },
                    InstanceTrigger::Now,
                    TaskOptions::new(128).unwrap(),
                )
                .await
                .unwrap();
        }
        until(|| store.finish_calls.load(Ordering::Acquire) == 1).await;
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            loop {
                let result = host
                    .service
                    .submit_after(
                        Probe {
                            wait: false,
                            failures: 0,
                        },
                        std::time::Duration::from_secs(30),
                        TaskOptions::new(128).unwrap(),
                    )
                    .await;
                if matches!(
                    result,
                    Err(TaskSubmitError::Storage(TaskStoreError::Unavailable))
                ) {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(store.finish_calls.load(Ordering::Acquire), 1);
        assert_eq!(
            host.service.shutdown().await,
            Err(TaskControlError::OwnerUnavailable)
        );
    }
}
