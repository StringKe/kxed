use super::FaultStore;
use kxed_runtime::task::storage::{
    GraphAppendOutcome, GraphChildAdmission, GraphChildBatch, GraphChildrenQuery, GraphDefinition,
    GraphMapCheckpoint, GraphProgress, GraphStore, StoredGraph, StoredGraphChild, TaskLease,
    TaskStoreError,
};
use kxed_runtime::task::TaskFuture;
use sea_orm::{ConnectionTrait, TransactionTrait};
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
            let confirmed = batch
                .children
                .last()
                .map_or(0, |child| child.ordinal as usize + 1);
            self.graph_appends
                .lock()
                .unwrap()
                .push(batch.children.len());
            let outcome = self.inner.append_graph_children(batch).await?;
            if matches!(
                outcome,
                GraphAppendOutcome::Inserted | GraphAppendOutcome::Existing
            ) {
                self.graph_confirmed_len
                    .fetch_max(confirmed, Ordering::Release);
            }
            let lock = self.lock_graph_after_append.lock().unwrap().take();
            if let Some((database, held)) = lock {
                let transaction = database.begin().await.unwrap();
                let select = format!(
                    "SELECT root_id FROM kxed_task_graphs WHERE root_id = '{id}' FOR UPDATE"
                );
                transaction.execute_unprepared(&select).await.unwrap();
                tokio::spawn(async move {
                    tokio::time::sleep(held).await;
                    transaction.rollback().await.unwrap();
                });
            }
            let hold = self.hold_child_reply_ms.swap(0, Ordering::AcqRel);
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
        let dead = self.dead_graph_children.load(Ordering::Acquire);
        self.graph_reads
            .lock()
            .unwrap()
            .push((query.after, query.limit));
        Box::pin(async move {
            let mut page = self.inner.graph_children(query).await?;
            if dead {
                for child in page.iter_mut().flatten() {
                    child.task.status = kxed_runtime::task::TaskStatus::Dead;
                }
            }
            Ok(page)
        })
    }
}

mod batch;
mod cancel;
mod completion;
mod dead_child;
mod paging;

#[tokio::test]
async fn unknown_child_and_mapper_checkpoint_replies_are_retried_without_repeating_handlers() {
    use super::super::graph_service::support::{result, single_slot, Fold, Host};
    use super::super::support::DatabaseFixture;
    use kxed_runtime::task::TaskOutcome;
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.lose_child_reply.store(true, Ordering::Release);
    store
        .lose_map_checkpoint_reply
        .store(true, Ordering::Release);
    let host = Host::new(store, 1, single_slot()).await;
    let task = host
        .service
        .submit(Fold::new(3))
        .max_result(512)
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
async fn an_unknown_mapper_checkpoint_reply_retries_before_the_next_idle_poll() {
    use super::super::graph_service::support::{Fold, Host};
    use super::super::service_support::{settings, settled, EVENT_LIMIT};
    use super::super::support::{wake_driven, DatabaseFixture};
    use kxed_runtime::task::TaskOutcome;
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store
        .lose_map_checkpoint_reply
        .store(true, Ordering::Release);
    let host = Host::new(store.clone(), 1, wake_driven(settings())).await;
    let task = host
        .service
        .submit(Fold::new(3))
        .max_result(512)
        .await
        .unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&task))
        .await
        .expect("图检查点确认丢失后必须短退避重试，不能等待 idle poll")
        .unwrap();
    assert!(
        matches!(outcome.as_ref(), TaskOutcome::Succeeded(_)),
        "{outcome:?}"
    );
    assert!(!store.lose_map_checkpoint_reply.load(Ordering::Acquire));
    host.service.shutdown().await.unwrap();
}

/// 单次 child 提示触发的领取遇上图行锁且持锁时长超过短退避，后续封口与检查点无新提示时仍在下一轮空闲轮询前重领。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL, MySQL or TiDB)"]
async fn a_child_skipped_behind_a_locked_graph_row_is_claimed_before_the_next_idle_poll() {
    use super::super::graph_service::support::{Fold, Host};
    use super::super::service_support::{settings, settled, EVENT_LIMIT};
    use super::super::support::{row_lock_fixture, wake_driven};
    use kxed_runtime::task::TaskOutcome;
    let fixture = row_lock_fixture().await;
    let store = FaultStore::new(fixture.store.clone());
    *store.lock_graph_after_append.lock().unwrap() =
        Some((fixture.database.clone(), Duration::from_millis(500)));
    let host = Host::new(store.clone(), 1, wake_driven(settings())).await;
    let task = host
        .service
        .submit(Fold::new(1))
        .max_result(512)
        .await
        .unwrap();
    let Ok(outcome) = tokio::time::timeout(EVENT_LIMIT, settled(&task)).await else {
        panic!(
            "被锁跳过的 child 必须在退避后重领，不能等待 idle poll，status: {:?}",
            task.status().await
        );
    };
    let outcome = outcome.unwrap();
    assert!(
        matches!(outcome.as_ref(), TaskOutcome::Succeeded(_)),
        "{outcome:?}"
    );
    assert!(store.lock_graph_after_append.lock().unwrap().is_none());
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_unconfirmed_root_renewal_retries_before_the_next_idle_poll() {
    use super::super::graph_service::support::{Fold, Host, Pause};
    use super::super::service_support::{settings, until};
    use super::super::support::DatabaseFixture;

    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let mut settings = settings();
    settings.storage_poll_interval = Some(Duration::from_secs(5));
    settings.storage_lease_duration = Duration::from_secs(15);
    let retried = kxed_core::testing::geometric_midpoint(
        settings.control_timeout(),
        settings.storage_poll_interval(),
    );
    let host = Host::new(store.clone(), 1, settings).await;
    let mut task = Fold::new(3);
    task.pause = Pause::Map;
    host.service.submit(task).max_result(512).await.unwrap();
    until(|| host.stages.paused.load(Ordering::Acquire) == 1).await;
    store.fail_renewals.store(2, Ordering::Release);
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while store.fail_renewals.load(Ordering::Acquire) == 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::timeout(retried, async {
        while store.fail_renewals.load(Ordering::Acquire) > 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("图根续租未确认后必须短退避重试，不能等待 5 秒 idle poll");
    host.service.shutdown().await.unwrap();
}
