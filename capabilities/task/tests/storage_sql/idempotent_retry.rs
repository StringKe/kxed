use super::support::{admission, connect, DatabaseFixture};
use kxed_task::storage::{TaskStore, TaskStoreError};
use kxed_task::TaskId;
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

/// 批次已开始后调用方到期只能得到 `CommitUnknown`，此时按 id 查不到不代表没写入；
/// 写锁释放后批次照常提交，在途期间同键重提返回原 id，不产生第二个 Task。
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
        fixture.store.admit_within(task.clone(), deadline()).await,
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
        fixture
            .store
            .admit_within(candidate.clone(), deadline())
            .await,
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
