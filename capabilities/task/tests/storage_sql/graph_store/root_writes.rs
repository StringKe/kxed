use super::claim_locking::lock_graph;
use super::{child, child_claim, definition, root, DatabaseFixture};
use bytes::Bytes;
use kxed_task::storage::{GraphStore, TaskCheckpoint, TaskStore};
use kxed_task::TaskMode;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DbBackend, TransactionTrait};
use std::time::Duration;

/// root 的检查点持有 root 任务行的写锁时，领取仍放行它的 child；领取若锁 root 行会跳过整图，反过来也会挡住检查点。
#[tokio::test]
async fn a_claim_leases_children_while_a_root_checkpoint_is_uncommitted() {
    let fixture = DatabaseFixture::new().await;
    if fixture.database.get_database_backend() == DbBackend::Sqlite {
        eprintln!("SKIP: SQLite serializes writers and has no row locks to skip");
        return;
    }
    let root = root(&fixture, definition(TaskMode::Map)).await;
    for ordinal in 0..2 {
        fixture
            .store
            .append_graph_child(child(root, ordinal, &ordinal.to_string()))
            .await
            .unwrap();
    }
    let writer = fixture.database.begin().await.unwrap();
    let checkpoint = Query::update()
        .table("kxed_task_records")
        .value("input", b"uncommitted-checkpoint".to_vec())
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(root.id.to_string()))
        .to_owned();
    assert_eq!(
        writer.execute(&checkpoint).await.unwrap().rows_affected(),
        1
    );
    let claimer = fixture.reconnect().await;
    let claimed = tokio::time::timeout(Duration::from_secs(2), claimer.claim(child_claim(2)))
        .await
        .expect("claim waited for an uncommitted root checkpoint")
        .unwrap();
    assert_eq!(claimed.len(), 2);
    writer.rollback().await.unwrap();
}

#[tokio::test]
async fn root_checkpoint_and_renewal_do_not_wait_for_a_claimer_holding_the_graph() {
    let fixture = DatabaseFixture::new().await;
    if fixture.database.get_database_backend() == DbBackend::Sqlite {
        eprintln!("SKIP: SQLite serializes writers and has no row locks to wait on");
        return;
    }
    let root = root(&fixture, definition(TaskMode::Map)).await;
    fixture
        .store
        .append_graph_child(child(root, 0, "0"))
        .await
        .unwrap();
    let status = fixture
        .store
        .inspect(root.id)
        .await
        .unwrap()
        .unwrap()
        .status;
    let blocker = lock_graph(&fixture, root).await;
    let writer = fixture.reconnect().await;
    let progress = TaskCheckpoint {
        input: Bytes::from_static(b"map-progress"),
        due_unix_millis: i64::MAX,
        status,
        attempt: 1,
        sequence: 1,
    };
    let (checkpointed, renewed) = tokio::time::timeout(Duration::from_secs(2), async {
        let checkpointed = writer.checkpoint(root, progress).await;
        (
            checkpointed,
            writer.renew(root, Duration::from_secs(60)).await,
        )
    })
    .await
    .expect("root write waited for a claimer holding the graph");
    assert!(checkpointed.unwrap());
    assert!(renewed.unwrap());
    blocker.rollback().await.unwrap();
}
