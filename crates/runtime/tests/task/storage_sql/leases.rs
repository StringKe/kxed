use super::support::{DatabaseFixture, admission, claim};
use kxed_runtime::task::TaskStatus;
use kxed_runtime::task::storage::{TaskStore, TaskStoreError};
use sea_orm::ConnectionTrait;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use std::collections::HashSet;
use std::time::Duration;

#[tokio::test]
async fn independent_connections_claim_each_task_once() {
    let fixture = DatabaseFixture::new().await;
    let other = fixture.reconnect().await;
    for _ in 0..16 {
        fixture.store.admit(admission()).await.unwrap();
    }
    let (left, right) = tokio::join!(fixture.store.claim(claim(1)), other.claim(claim(2)));
    let claimed = left
        .unwrap()
        .into_iter()
        .chain(right.unwrap())
        .collect::<Vec<_>>();
    assert_eq!(claimed.len(), 16);
    assert_eq!(
        claimed
            .iter()
            .map(|task| task.admission.id)
            .collect::<HashSet<_>>()
            .len(),
        16
    );
    assert!(
        claimed
            .iter()
            .all(|task| task.status == TaskStatus::Running && task.lease.is_some())
    );
    assert!(fixture.store.claim(claim(3)).await.unwrap().is_empty());
}

#[tokio::test]
async fn concurrent_claims_with_the_same_owner_never_return_the_same_lease_twice() {
    let fixture = DatabaseFixture::new().await;
    let other = fixture.reconnect().await;
    for _ in 0..16 {
        fixture.store.admit(admission()).await.unwrap();
    }
    let (left, right) = tokio::join!(fixture.store.claim(claim(1)), other.claim(claim(1)));
    let ids = left
        .unwrap()
        .into_iter()
        .chain(right.unwrap())
        .map(|task| task.admission.id)
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 16);
    assert_eq!(ids.into_iter().collect::<HashSet<_>>().len(), 16);
}

#[tokio::test]
async fn expired_owner_cannot_renew_finish_or_release_a_replacement() {
    let fixture = DatabaseFixture::new().await;
    let other = fixture.reconnect().await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let mut short = claim(1);
    short.lease_for = Duration::from_millis(80);
    let old = fixture
        .store
        .claim(short)
        .await
        .unwrap()
        .remove(0)
        .lease
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        !fixture
            .store
            .renew(old, Duration::from_secs(5))
            .await
            .unwrap()
    );
    assert!(
        !fixture
            .store
            .finish(
                old,
                TaskStatus::Succeeded,
                "stale".into(),
                Duration::from_secs(1)
            )
            .await
            .unwrap()
    );
    let new = other
        .claim(claim(2))
        .await
        .unwrap()
        .remove(0)
        .lease
        .unwrap();
    assert!(new.generation > old.generation);
    assert!(!fixture.store.release(old).await.unwrap());
    assert!(
        !fixture
            .store
            .finish(
                old,
                TaskStatus::Succeeded,
                "stale".into(),
                Duration::from_secs(1)
            )
            .await
            .unwrap()
    );
    assert!(
        other
            .finish(
                new,
                TaskStatus::Succeeded,
                "current".into(),
                Duration::from_secs(1)
            )
            .await
            .unwrap()
    );
    assert_eq!(
        fixture
            .store
            .get(task.id)
            .await
            .unwrap()
            .unwrap()
            .result
            .unwrap(),
        "current"
    );
}

#[tokio::test]
async fn release_preserves_the_fence_and_allows_immediate_handoff() {
    let fixture = DatabaseFixture::new().await;
    fixture.store.admit(admission()).await.unwrap();
    let old = fixture
        .store
        .claim(claim(1))
        .await
        .unwrap()
        .remove(0)
        .lease
        .unwrap();
    assert!(
        fixture
            .store
            .renew(old, Duration::from_secs(10))
            .await
            .unwrap()
    );
    assert!(fixture.store.release(old).await.unwrap());
    let new = fixture
        .store
        .claim(claim(1))
        .await
        .unwrap()
        .remove(0)
        .lease
        .unwrap();
    assert!(new.generation > old.generation);
    assert!(
        !fixture
            .store
            .renew(old, Duration::from_secs(10))
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn claims_filter_unknown_declarations_and_future_tasks() {
    let fixture = DatabaseFixture::new().await;
    let mut unknown = admission();
    unknown.task_type.name = "unsupported".into();
    fixture.store.admit(unknown).await.unwrap();
    let mut future = admission();
    future.due_unix_ms = i64::MAX;
    future.scheduled = true;
    fixture.store.admit(future.clone()).await.unwrap();
    let ready = admission();
    fixture.store.admit(ready.clone()).await.unwrap();
    let mut request = claim(1);
    request.limit = 1;
    let claimed = fixture.store.claim(request).await.unwrap();
    assert_eq!(claimed[0].admission.id, ready.id);
    assert_eq!(
        fixture.store.get(future.id).await.unwrap().unwrap().status,
        TaskStatus::Scheduled
    );
    let mut invalid = claim(2);
    invalid.limit = 0;
    assert!(matches!(
        fixture.store.claim(invalid).await,
        Err(TaskStoreError::InvalidRecord)
    ));
}

#[tokio::test]
async fn a_pruned_identifier_cannot_revive_an_old_lease() {
    let fixture = DatabaseFixture::new().await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let old = fixture
        .store
        .claim(claim(1))
        .await
        .unwrap()
        .remove(0)
        .lease
        .unwrap();
    fixture
        .store
        .finish(
            old,
            TaskStatus::Succeeded,
            "first".into(),
            Duration::from_secs(60),
        )
        .await
        .unwrap();
    let expired = Query::update()
        .table("kxed_task_records")
        .value("expires", 1_i64)
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .to_owned();
    fixture.database.execute(&expired).await.unwrap();
    assert_eq!(fixture.store.prune(1, Duration::ZERO).await.unwrap(), 1);
    fixture.store.admit(task).await.unwrap();
    let new = fixture
        .store
        .claim(claim(1))
        .await
        .unwrap()
        .remove(0)
        .lease
        .unwrap();
    assert_eq!(old.id, new.id);
    assert_eq!(old.owner, new.owner);
    assert_eq!(old.generation, new.generation);
    assert_ne!(old.incarnation, new.incarnation);
    assert!(
        !fixture
            .store
            .renew(old, Duration::from_secs(5))
            .await
            .unwrap()
    );
    assert!(!fixture.store.release(old).await.unwrap());
    assert!(
        !fixture
            .store
            .finish(
                old,
                TaskStatus::Succeeded,
                "stale".into(),
                Duration::from_secs(10)
            )
            .await
            .unwrap()
    );
    assert!(
        fixture
            .store
            .finish(
                new,
                TaskStatus::Succeeded,
                "second".into(),
                Duration::from_secs(10)
            )
            .await
            .unwrap()
    );
}
