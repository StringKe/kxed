use super::support::{DatabaseFixture, admission, connect};
use kxed_runtime::task::TaskId;
use kxed_runtime::task::storage::{TaskStore, TaskStoreError};
use sea_orm::{SqliteTransactionMode, TransactionOptions, TransactionTrait};
use std::time::Duration;

/// 外部连接用 BEGIN IMMEDIATE 占住 SQLite 写锁，group commit 的批次开始后停在等锁上。
fn immediate() -> TransactionOptions {
    TransactionOptions {
        sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
        ..TransactionOptions::default()
    }
}

fn fresh_id() -> TaskId {
    TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes())
}

fn deadline() -> tokio::time::Instant {
    tokio::time::Instant::now() + Duration::from_millis(200)
}

/// 批次启动后调用方超时返回 `CommitUnknown`；写锁释放后批次照常提交，在途期间同键重提返回原 id 而不产生重复任务。
#[tokio::test]
async fn sqlite_key_resubmitted_while_its_batch_is_in_flight_returns_the_original_task() {
    let fixture = DatabaseFixture::new().await;
    assert!(
        fixture.url.starts_with("sqlite"),
        "services rounds leaves sqlite_ cases out of server rounds"
    );
    let blocker = connect(&fixture.url).await;
    let held = blocker.begin_with_options(immediate()).await.unwrap();
    let mut task = admission();
    task.idempotency = Some([11; 32]);
    assert_eq!(
        fixture.store.admit_by(task.clone(), deadline()).await,
        Err(TaskStoreError::CommitUnknown(task.id))
    );
    assert!(fixture.store.get(task.id).await.unwrap().is_none());
    let mut retry = task.clone();
    retry.id = fresh_id();
    let retry_id = retry.id;
    let resubmitted = {
        let store = fixture.store.clone();
        tokio::spawn(async move { store.admit(retry).await })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    held.rollback().await.unwrap();
    assert_eq!(resubmitted.await.unwrap(), Ok(task.id));
    assert!(fixture.store.get(task.id).await.unwrap().is_some());
    assert!(fixture.store.get(retry_id).await.unwrap().is_none());
}

/// 键已落在原 Task 上时，再次提交在途到期得到的 TaskId 只是这次的候选 id：它永远查不到，同键重提仍返回原 id。
#[tokio::test]
async fn sqlite_commit_unknown_for_an_existing_key_names_a_candidate_that_is_never_written() {
    let fixture = DatabaseFixture::new().await;
    assert!(
        fixture.url.starts_with("sqlite"),
        "services rounds leaves sqlite_ cases out of server rounds"
    );
    let mut original = admission();
    original.idempotency = Some([12; 32]);
    assert_eq!(fixture.store.admit(original.clone()).await, Ok(original.id));
    let blocker = connect(&fixture.url).await;
    let held = blocker.begin_with_options(immediate()).await.unwrap();
    let mut candidate = original.clone();
    candidate.id = fresh_id();
    assert_eq!(
        fixture.store.admit_by(candidate.clone(), deadline()).await,
        Err(TaskStoreError::CommitUnknown(candidate.id))
    );
    held.rollback().await.unwrap();
    // 屏障接纳排在停住的批次之后，它返回时那一批已经结束。
    let barrier = fixture.store.admit(admission()).await.unwrap();
    assert!(fixture.store.get(barrier).await.unwrap().is_some());
    assert!(fixture.store.get(candidate.id).await.unwrap().is_none());
    let mut retry = original.clone();
    retry.id = fresh_id();
    assert_eq!(fixture.store.admit(retry).await, Ok(original.id));
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (MySQL or TiDB)"]
async fn a_duplicate_admitted_after_the_transaction_snapshot_still_has_one_owner() {
    use kxed_core::audit::Actor;
    use sea_orm::sea_query::{Expr, ExprTrait, Query};
    use sea_orm::{ConnectionTrait, DbBackend};

    let fixture = super::support::row_lock_fixture().await;
    if fixture.database.get_database_backend() != DbBackend::MySql {
        return;
    }
    let other = fixture.reconnect().await;
    for key in 1..=4 {
        let mut first = admission();
        first.idempotency = Some([key; 32]);
        let mut retry = first.clone();
        retry.id = fresh_id();
        let prior = if key % 2 == 0 {
            Some(other.admit(retry.clone()).await.unwrap())
        } else {
            None
        };
        let tx = fixture.database.begin().await.unwrap();
        let snapshot = Query::select()
            .column("id")
            .from("kxed_task_records")
            .and_where(Expr::col("namespace").eq(&fixture.namespace))
            .and_where(Expr::col("id").eq(first.id.to_string()))
            .to_owned();
        assert!(tx.query_one(&snapshot).await.unwrap().is_none());
        if let Some(id) = prior {
            other
                .cancel(
                    id,
                    "cancelled".into(),
                    Duration::from_secs(60),
                    Actor::system(),
                )
                .await
                .unwrap();
            let expired = Query::update()
                .table("kxed_task_records")
                .value("expires", 1_i64)
                .and_where(Expr::col("namespace").eq(&fixture.namespace))
                .and_where(Expr::col("id").eq(id.to_string()))
                .to_owned();
            assert_eq!(
                fixture
                    .database
                    .execute(&expired)
                    .await
                    .unwrap()
                    .rows_affected(),
                1
            );
        }
        let expected = first.id;
        assert_eq!(other.admit(first).await, Ok(expected));
        assert!(
            fixture
                .database
                .query_one(&snapshot)
                .await
                .unwrap()
                .is_some()
        );
        assert!(
            tx.query_one(&snapshot).await.unwrap().is_none(),
            "the fixture must preserve the pre-insert snapshot"
        );
        retry.id = fresh_id();
        assert_eq!(
            fixture.store.admit_within(&tx, retry.clone()).await,
            Ok(expected)
        );
        retry.fingerprint[0] ^= key;
        assert_eq!(
            fixture.store.admit_within(&tx, retry).await,
            Err(TaskStoreError::IdempotencyConflict)
        );
        tx.commit().await.unwrap();
    }
}
