use super::{child, child_claim, children, definition, root, DatabaseFixture};
use kxed_task::storage::{GraphMapCheckpoint, GraphStore, TaskStore, TaskStoreError};
use kxed_task::{TaskMode, TaskStatus};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::ConnectionTrait;
use std::time::Duration;

#[tokio::test]
async fn child_result_retention_follows_the_root_and_cleanup_leaves_no_graph_rows() {
    let fixture = DatabaseFixture::new().await;
    let root = root(&fixture, definition(TaskMode::Map)).await;
    let request = child(root, 0, "child");
    fixture
        .store
        .append_graph_child(request.clone())
        .await
        .unwrap();
    let lease = fixture.store.claim(child_claim(2)).await.unwrap()[0]
        .lease
        .unwrap();
    fixture
        .store
        .finish(
            lease,
            TaskStatus::Succeeded,
            "retained".into(),
            Duration::from_millis(10),
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert_eq!(fixture.store.prune(64, Duration::ZERO).await.unwrap(), 0);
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
    fixture
        .store
        .finish(
            root,
            TaskStatus::Succeeded,
            "root-done".into(),
            Duration::from_millis(500),
        )
        .await
        .unwrap();
    assert!(fixture.store.get(request.task.id).await.unwrap().is_some());
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(fixture.store.get(request.task.id).await.unwrap().is_none());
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
