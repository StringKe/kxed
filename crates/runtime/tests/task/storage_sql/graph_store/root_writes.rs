use super::claim_locking::lock_graph;
use super::{child, child_claim, definition, root};
use bytes::Bytes;
use kxed_runtime::task::TaskMode;
use kxed_runtime::task::storage::{GraphAppendOutcome, GraphStore, TaskCheckpoint, TaskStore};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, TransactionTrait};
use std::time::Duration;

/// root 的检查点持有 root 任务行的写锁时，领取仍放行它的 child；领取若锁 root 行会跳过整图，反过来也会挡住检查点。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or MySQL)"]
async fn a_claim_leases_children_while_a_root_checkpoint_is_uncommitted() {
    let fixture = crate::support::row_lock_fixture().await;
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
    let claimed = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        claimer.claim(child_claim(2)),
    )
    .await
    .expect("claim waited for an uncommitted root checkpoint")
    .unwrap();
    assert_eq!(claimed.len(), 2);
    writer.rollback().await.unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or MySQL)"]
async fn root_checkpoint_and_renewal_do_not_wait_for_a_claimer_holding_the_graph() {
    let fixture = crate::support::row_lock_fixture().await;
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
        .found()
        .unwrap()
        .status;
    let blocker = lock_graph(&fixture, root).await;
    let writer = fixture.reconnect().await;
    let progress = TaskCheckpoint {
        input: Bytes::from_static(b"map-progress"),
        due_unix_ms: i64::MAX,
        status,
        attempt: 1,
        sequence: 1,
    };
    let (checkpointed, renewed) = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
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

/// emit 等待 root 行锁期间 root 被接管提交：获锁后读取最新提交，避免 TiDB 可重复读快照停留在前一代 generation。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or MySQL)"]
async fn an_emit_waiting_for_the_root_lock_sees_a_takeover_committed_meanwhile() {
    emit_across_change(RootChange::Generation, GraphAppendOutcome::Fenced).await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or MySQL)"]
async fn a_waiting_emit_rechecks_the_lease_and_the_graph_after_locking() {
    for (change, expected) in [
        (RootChange::Unchanged, GraphAppendOutcome::Inserted),
        (RootChange::Expired, GraphAppendOutcome::Fenced),
        (RootChange::Sealed, GraphAppendOutcome::Sealed),
    ] {
        emit_across_change(change, expected).await;
    }
}

#[derive(Debug)]
enum RootChange {
    Generation,
    Expired,
    Sealed,
    Unchanged,
}

async fn emit_across_change(change: RootChange, expected: GraphAppendOutcome) {
    let fixture = crate::support::row_lock_fixture().await;
    let root = root(&fixture, definition(TaskMode::Map)).await;
    let by_root = || {
        Query::select()
            .column("id")
            .from("kxed_task_records")
            .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
            .and_where(Expr::col("id").eq(root.id.to_string()))
            .to_owned()
    };
    let blocker = fixture.database.begin().await.unwrap();
    assert!(
        blocker
            .query_one(&by_root().lock_exclusive().to_owned())
            .await
            .unwrap()
            .is_some()
    );
    let emitter = fixture.reconnect().await;
    let emit = tokio::spawn(async move { emitter.append_graph_child(child(root, 0, "0")).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!emit.is_finished(), "emit did not wait for the root lock");
    if !matches!(change, RootChange::Unchanged) {
        let mut update = Query::update();
        let (table, key) = match change {
            RootChange::Generation => {
                update.value("generation", Expr::col("generation").add(1));
                ("kxed_task_records", "id")
            }
            RootChange::Expired => {
                update.value("lease_until", 1_i64);
                ("kxed_task_records", "id")
            }
            RootChange::Sealed => {
                update.value("sealed", 1_i64);
                ("kxed_task_graphs", "root_id")
            }
            RootChange::Unchanged => unreachable!(),
        };
        update
            .table(table)
            .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
            .and_where(Expr::col(key).eq(root.id.to_string()));
        assert_eq!(blocker.execute(&update).await.unwrap().rows_affected(), 1);
    }
    blocker.commit().await.unwrap();
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, emit)
        .await
        .expect("emit stayed blocked after the root lock was released")
        .unwrap()
        .unwrap();
    assert_eq!(outcome, expected, "{change:?}");
    let linked = Query::select()
        .expr(Expr::col("root_id").count())
        .from("kxed_task_graph_children")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("root_id").eq(root.id.to_string()))
        .to_owned();
    let row = fixture.database.query_one(&linked).await.unwrap().unwrap();
    assert_eq!(
        row.try_get_by_index::<i64>(0).unwrap(),
        i64::from(expected == GraphAppendOutcome::Inserted),
        "{change:?}"
    );
}

/// emit 在 root 行锁上越过调用方期限：事务继续到提交，同一批的重试读到 `Existing`。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or MySQL)"]
async fn an_emit_past_its_caller_deadline_still_commits() {
    let fixture = crate::support::row_lock_fixture().await;
    let root = root(&fixture, definition(TaskMode::Map)).await;
    let blocker = fixture.database.begin().await.unwrap();
    let lock = Query::select()
        .column("id")
        .from("kxed_task_records")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(root.id.to_string()))
        .lock_exclusive()
        .to_owned();
    assert!(blocker.query_one(&lock).await.unwrap().is_some());
    let emitted = child(root, 0, "0");
    let emit = fixture.store.append_graph_child(emitted.clone());
    assert!(
        tokio::time::timeout(Duration::from_millis(300), emit)
            .await
            .is_err()
    );
    blocker.rollback().await.unwrap();
    let linked = Query::select()
        .expr(Expr::col("root_id").count())
        .from("kxed_task_graph_children")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("root_id").eq(root.id.to_string()))
        .to_owned();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            let row = fixture.database.query_one(&linked).await.unwrap().unwrap();
            if row.try_get_by_index::<i64>(0).unwrap() == 1 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the abandoned emit was rolled back");
    assert_eq!(
        fixture.store.append_graph_child(emitted).await.unwrap(),
        GraphAppendOutcome::Existing
    );
}
