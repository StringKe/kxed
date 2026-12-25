use super::support::{DatabaseFixture, admission, claim};
use futures_util::future::join_all;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{TaskStore, TaskStoreError};
use kxed_runtime::task::{TaskId, TaskStatus};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, TransactionTrait};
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
            .cancel(task.id, "cancelled".into(), ttl, Actor::system())
            .await
            .unwrap(),
        Some(TaskStatus::Cancelled)
    );
    assert!(
        !fixture
            .store
            .finish(lease, TaskStatus::Succeeded, "late".into(), ttl)
            .await
            .unwrap()
    );
    assert!(!fixture.store.renew(lease, ttl).await.unwrap());
    assert_eq!(
        fixture
            .store
            .cancel(task.id, "replaced".into(), ttl, Actor::system())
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
        other.cancel(task.id, "cancelled".into(), ttl, Actor::system())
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_writes_on_one_store_each_receive_their_own_outcome() {
    let fixture = DatabaseFixture::new().await;
    let store = &fixture.store;
    let mut keyed = admission();
    keyed.idempotency = Some([9; 32]);
    store.admit(keyed.clone()).await.unwrap();
    let mut retry = keyed.clone();
    retry.id = TaskId::from_bytes([3; 16]);
    let mut conflicting = retry.clone();
    conflicting.id = TaskId::from_bytes([4; 16]);
    conflicting.fingerprint = [1; 32];
    let fresh: Vec<_> = (0..40).map(|_| admission()).collect();
    let (retried, conflicted, duplicated, admitted) = tokio::join!(
        store.admit(retry),
        store.admit(conflicting),
        store.admit(fresh[0].clone()),
        join_all(fresh.iter().cloned().map(|task| store.admit(task)))
    );
    assert_eq!(retried, Ok(keyed.id));
    assert_eq!(conflicted, Err(TaskStoreError::IdempotencyConflict));
    assert_eq!(duplicated, Ok(fresh[0].id));
    let expected: Vec<_> = fresh.iter().map(|task| Ok(task.id)).collect();
    assert_eq!(admitted, expected);

    let leases: Vec<_> = store
        .claim(claim(1))
        .await
        .unwrap()
        .into_iter()
        .map(|record| record.lease.unwrap())
        .collect();
    assert_eq!(leases.len(), fresh.len() + 1);
    let mut stale = leases[0];
    stale.generation += 1;
    let ttl = Duration::from_secs(60);
    let (stale, finished) = tokio::join!(
        store.finish(stale, TaskStatus::Failed, "stale".into(), ttl),
        join_all(leases.iter().map(|lease| store.finish(
            *lease,
            TaskStatus::Succeeded,
            lease.id.to_string().into(),
            ttl
        )))
    );
    assert_eq!(stale, Ok(false));
    assert!(finished.iter().all(|finished| *finished == Ok(true)));
    for lease in &leases {
        let stored = store.get(lease.id).await.unwrap().unwrap();
        assert_eq!(stored.status, TaskStatus::Succeeded);
        assert_eq!(stored.result.unwrap(), lease.id.to_string());
    }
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
            .cancel(
                task.id,
                "cancelled".into(),
                Duration::from_secs(60),
                Actor::system(),
            )
            .await
            .unwrap();
    }
    assert_eq!(fixture.store.prune(64, Duration::ZERO).await.unwrap(), 0);
    let expired = Query::update()
        .table("kxed_task_records")
        .value("expires", 1_i64)
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .to_owned();
    fixture.database.execute(&expired).await.unwrap();
    assert_eq!(fixture.store.prune(2, Duration::ZERO).await.unwrap(), 2);
    assert_eq!(fixture.store.prune(2, Duration::ZERO).await.unwrap(), 1);
    assert_eq!(fixture.store.prune(2, Duration::ZERO).await.unwrap(), 0);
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
    assert!(
        fixture
            .store
            .get(lease.id)
            .await
            .unwrap()
            .unwrap()
            .result
            .is_none()
    );
    assert_eq!(
        fixture
            .store
            .finish(
                lease,
                TaskStatus::Succeeded,
                vec![0; kxed_runtime::task::storage::MAX_STORED_TASK_BYTES + 1].into(),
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
        .cancel(
            task.id,
            "cancelled".into(),
            Duration::from_millis(80),
            Actor::system(),
        )
        .await
        .unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while fixture.store.get(task.id).await.unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(fixture.store.prune(1, Duration::ZERO).await.unwrap(), 1);
}

/// 终态提交在行锁上越过调用方期限：事务继续到提交，同一租约的重试按 fence 返回 false。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or MySQL)"]
async fn a_finish_past_its_caller_deadline_still_commits() {
    let fixture = crate::support::row_lock_fixture().await;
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
    let blocker = fixture.database.begin().await.unwrap();
    let row = Query::select()
        .column("id")
        .from("kxed_task_records")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(task.id.to_string()))
        .lock_exclusive()
        .to_owned();
    assert!(blocker.query_one(&row).await.unwrap().is_some());
    let ttl = Duration::from_secs(10);
    let finish = fixture
        .store
        .finish(lease, TaskStatus::Succeeded, "done".into(), ttl);
    assert!(
        tokio::time::timeout(Duration::from_millis(300), finish)
            .await
            .is_err()
    );
    blocker.rollback().await.unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !fixture
            .store
            .inspect(task.id)
            .await
            .unwrap()
            .found()
            .unwrap()
            .status
            .is_terminal()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the abandoned finish was rolled back");
    assert!(
        !fixture
            .store
            .finish(lease, TaskStatus::Succeeded, "done".into(), ttl)
            .await
            .unwrap()
    );
}
