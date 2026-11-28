use super::{child, child_claim, children, definition, root, DatabaseFixture};
use crate::service_support::{until_async, UNTESTED_LEASE};
use crate::support::{admission, claim};
use kxed_runtime::task::storage::{
    GraphChildAdmission, GraphMapCheckpoint, GraphStore, TaskLease, TaskStore, TaskStoreError,
};
use kxed_runtime::task::{TaskMode, TaskStatus};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::ConnectionTrait;
use std::time::Duration;

/// 存储侧最短的保留期：到期按数据库时钟判断，用例轮询可观测结果，不用本机 sleep 等。
const EXPIRED: Duration = Duration::from_millis(1);

/// 根之外的独立记录在子结果之后以同样的保留期结束；它读不到时，数据库时钟一定已越过子结果自己的保留期。
async fn witness_expiry(fixture: &DatabaseFixture) {
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let mut request = claim(3);
    request.lease_for = UNTESTED_LEASE;
    let lease = fixture.store.claim(request).await.unwrap()[0]
        .lease
        .unwrap();
    let finished = fixture
        .store
        .finish(lease, TaskStatus::Succeeded, "witness".into(), EXPIRED);
    assert!(finished.await.unwrap());
    until_async(async || fixture.store.get(task.id).await.unwrap().is_none()).await;
}

async fn finished_child(fixture: &DatabaseFixture, root: TaskLease) -> GraphChildAdmission {
    let request = child(root, 0, "child");
    fixture
        .store
        .append_graph_child(request.clone())
        .await
        .unwrap();
    let lease = fixture.store.claim(child_claim(2)).await.unwrap()[0]
        .lease
        .unwrap();
    let finished = fixture
        .store
        .finish(lease, TaskStatus::Succeeded, "retained".into(), EXPIRED);
    assert!(finished.await.unwrap());
    request
}

async fn finish_root(fixture: &DatabaseFixture, root: TaskLease, retention: Duration) {
    fixture.store.seal_graph(root, 1).await.unwrap();
    fixture
        .store
        .checkpoint_graph_map(GraphMapCheckpoint {
            root,
            emitted: 1,
            mapper_state: None,
        })
        .await
        .unwrap();
    let finished = fixture
        .store
        .finish(root, TaskStatus::Succeeded, "root-done".into(), retention);
    assert!(finished.await.unwrap());
}

#[tokio::test]
async fn a_retained_root_keeps_its_finished_children_visible() {
    let fixture = DatabaseFixture::new().await;
    let root = root(&fixture, definition(TaskMode::Map)).await;
    let request = finished_child(&fixture, root).await;
    finish_root(&fixture, root, UNTESTED_LEASE).await;
    witness_expiry(&fixture).await;
    let stored = fixture.store.get(request.task.id).await.unwrap().unwrap();
    assert_eq!(stored.result.unwrap(), "retained");
}

#[tokio::test]
async fn child_result_retention_follows_the_root_and_cleanup_leaves_no_graph_rows() {
    let fixture = DatabaseFixture::new().await;
    let root = root(&fixture, definition(TaskMode::Map)).await;
    let request = finished_child(&fixture, root).await;
    witness_expiry(&fixture).await;
    assert_eq!(fixture.store.prune(64, Duration::ZERO).await.unwrap(), 1);
    assert_eq!(
        fixture
            .store
            .get(request.task.id)
            .await
            .unwrap()
            .unwrap()
            .result
            .unwrap(),
        "retained"
    );
    assert_eq!(
        fixture
            .store
            .inspect(request.task.id)
            .await
            .unwrap()
            .found()
            .unwrap()
            .result
            .unwrap(),
        "retained"
    );
    assert_eq!(
        fixture.store.admit(request.task.clone()).await.unwrap(),
        request.task.id
    );
    assert_eq!(
        fixture
            .store
            .graph_children(children(root))
            .await
            .unwrap()
            .unwrap()[0]
            .task
            .result
            .as_ref()
            .unwrap(),
        "retained"
    );
    finish_root(&fixture, root, EXPIRED).await;
    until_async(async || fixture.store.get(request.task.id).await.unwrap().is_none()).await;
    let mut removed = 0;
    for _ in 0..6 {
        let count = fixture.store.prune(1, Duration::ZERO).await.unwrap();
        assert!(count <= 1);
        removed += count;
    }
    assert_eq!(removed, 4);
    for table in [
        "kxed_task_graphs",
        "kxed_task_graph_children",
        "kxed_task_records",
    ] {
        let query = Query::select()
            .column("namespace")
            .from(table)
            .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
            .to_owned();
        assert!(fixture.database.query_all(&query).await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn unsupported_graph_storage_format_fails_health_and_access() {
    let fixture = DatabaseFixture::new().await;
    let root = root(&fixture, definition(TaskMode::Map)).await;
    fixture.store.health().await.unwrap();
    let corrupt = Query::update()
        .table("kxed_task_graphs")
        .value("format_version", 99_i64)
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .to_owned();
    fixture.database.execute(&corrupt).await.unwrap();
    assert_eq!(
        fixture.store.health().await,
        Err(TaskStoreError::CorruptRecord)
    );
    assert!(matches!(
        fixture.store.graph_progress(root).await,
        Err(TaskStoreError::CorruptRecord)
    ));
}
