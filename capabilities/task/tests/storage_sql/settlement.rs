use super::support::{admission, claim, DatabaseFixture};
use kxed_task::storage::{TaskStore, TaskStoreError};
use kxed_task::TaskStatus;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::ConnectionTrait;
use std::time::Duration;

#[tokio::test]
async fn cancellation_revokes_the_lease_and_is_terminal() {
    let fixture = DatabaseFixture::new().await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let lease = fixture
        .store
        .claim(claim(1))
        .await
        .unwrap()
        .remove(0)
        .lease
        .unwrap();
    let ttl = Duration::from_secs(10);
    assert_eq!(
        fixture
            .store
            .cancel(task.id, "cancelled".into(), ttl)
            .await
            .unwrap(),
        Some(TaskStatus::Cancelled)
    );
    assert!(!fixture
        .store
        .finish(lease, TaskStatus::Succeeded, "late".into(), ttl)
        .await
        .unwrap());
    assert!(!fixture.store.renew(lease, ttl).await.unwrap());
    assert_eq!(
        fixture
            .store
            .cancel(task.id, "replaced".into(), ttl)
            .await
            .unwrap(),
        Some(TaskStatus::Cancelled)
    );
    let stored = fixture
        .reconnect()
        .await
        .get(task.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.result.unwrap(), "cancelled");
    assert!(stored.lease.is_none());
}

#[tokio::test]
async fn concurrent_completion_and_cancellation_commit_one_result() {
    let fixture = DatabaseFixture::new().await;
    let other = fixture.reconnect().await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let lease = fixture
        .store
        .claim(claim(1))
        .await
        .unwrap()
        .remove(0)
        .lease
        .unwrap();
    let ttl = Duration::from_secs(10);
    let (finished, cancelled) = tokio::join!(
        fixture
            .store
            .finish(lease, TaskStatus::Succeeded, "done".into(), ttl),
        other.cancel(task.id, "cancelled".into(), ttl)
    );
    let result = fixture.store.get(task.id).await.unwrap().unwrap();
    if finished.unwrap() {
        assert_eq!(result.status, TaskStatus::Succeeded);
        assert_eq!(result.result.unwrap(), "done");
    } else {
        assert_eq!(result.status, TaskStatus::Cancelled);
        assert_eq!(result.result.unwrap(), "cancelled");
    }
    assert_eq!(cancelled.unwrap(), Some(result.status));
}

#[tokio::test]
async fn pruning_is_bounded_and_retains_nonterminal_jobs() {
    let fixture = DatabaseFixture::new().await;
    let pending = admission();
    fixture.store.admit(pending.clone()).await.unwrap();
    for _ in 0..3 {
        let task = admission();
        fixture.store.admit(task.clone()).await.unwrap();
        fixture
            .store
            .cancel(task.id, "cancelled".into(), Duration::from_secs(60))
            .await
            .unwrap();
    }
    assert_eq!(fixture.store.prune(64).await.unwrap(), 0);
    let expired = Query::update()
        .table("kxed_task_records")
        .value("expires", 0_i64)
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .to_owned();
    fixture.database.execute(&expired).await.unwrap();
    assert_eq!(fixture.store.prune(2).await.unwrap(), 2);
    assert_eq!(fixture.store.prune(2).await.unwrap(), 1);
    assert_eq!(fixture.store.prune(2).await.unwrap(), 0);
    assert!(fixture.store.get(pending.id).await.unwrap().is_some());
}

#[tokio::test]
async fn only_terminal_results_can_be_committed() {
    let fixture = DatabaseFixture::new().await;
    fixture.store.admit(admission()).await.unwrap();
    let lease = fixture
        .store
        .claim(claim(1))
        .await
        .unwrap()
        .remove(0)
        .lease
        .unwrap();
    assert_eq!(
        fixture
            .store
            .finish(
                lease,
                TaskStatus::Running,
                "invalid".into(),
                Duration::from_secs(1)
            )
            .await,
        Err(TaskStoreError::InvalidRecord)
    );
    assert!(fixture
        .store
        .get(lease.id)
        .await
        .unwrap()
        .unwrap()
        .result
        .is_none());
    assert_eq!(
        fixture
            .store
            .finish(
                lease,
                TaskStatus::Succeeded,
                vec![0; kxed_task::storage::MAX_STORED_TASK_BYTES + 1].into(),
                Duration::from_secs(1)
            )
            .await,
        Err(TaskStoreError::InvalidRecord)
    );
}

#[tokio::test]
async fn terminal_retention_uses_database_time() {
    let fixture = DatabaseFixture::new().await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    fixture
        .store
        .cancel(task.id, "cancelled".into(), Duration::from_millis(80))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture.store.get(task.id).await.unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(fixture.store.prune(1).await.unwrap(), 1);
}
