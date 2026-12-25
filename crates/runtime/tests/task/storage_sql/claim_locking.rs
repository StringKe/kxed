use super::service_support::{EVENT_LIMIT, UNTESTED_LEASE};
use super::support::{DatabaseFixture, admission, claim, connect};
use kxed_runtime::task::TaskStatus;
use kxed_runtime::task::storage::{StoredTask, TaskStore};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DbBackend, IsolationLevel, TransactionTrait};
use std::collections::HashSet;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_claimers_split_a_backlog_without_overlap_or_loss() {
    let fixture = DatabaseFixture::new().await;
    let mut admitted = HashSet::new();
    for _ in 0..96 {
        admitted.insert(fixture.store.admit(admission()).await.unwrap());
    }
    let mut workers = Vec::new();
    for owner in 1..=4 {
        let store = fixture.reconnect().await;
        workers.push(tokio::spawn(async move {
            let mut request = claim(owner);
            request.limit = 16;
            request.lease_for = UNTESTED_LEASE;
            let mut claimed = Vec::new();
            loop {
                let batch = store.claim(request.clone()).await.unwrap();
                if batch.is_empty() {
                    break claimed;
                }
                claimed.extend(batch);
            }
        }));
    }
    let mut claimed: Vec<StoredTask> = Vec::new();
    for worker in workers {
        claimed.extend(worker.await.unwrap());
    }
    let ids = claimed
        .iter()
        .map(|task| task.admission.id)
        .collect::<HashSet<_>>();
    assert_eq!(claimed.len(), 96, "a task was claimed twice or lost");
    assert_eq!(ids, admitted);
    assert!(fixture.store.claim(claim(9)).await.unwrap().is_empty());
    for task in &claimed {
        assert_eq!(task.status, TaskStatus::Running);
        let lease = task.lease.unwrap();
        assert!(fixture.store.renew(lease, UNTESTED_LEASE).await.unwrap());
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or MySQL)"]
async fn a_claim_skips_candidate_rows_locked_by_another_transaction() {
    let fixture = crate::support::row_lock_fixture().await;
    let held = fixture.store.admit(admission()).await.unwrap();
    let mut free = HashSet::new();
    for _ in 0..3 {
        free.insert(fixture.store.admit(admission()).await.unwrap());
    }
    let locker = connect(&fixture.url).await;
    let blocker = locker.begin().await.unwrap();
    let lock = Query::select()
        .column("id")
        .from("kxed_task_records")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(held.to_string()))
        .lock_exclusive()
        .to_owned();
    assert!(blocker.query_one(&lock).await.unwrap().is_some());
    let claimer = fixture.reconnect().await;
    let mut request = claim(2);
    request.lease_for = UNTESTED_LEASE;
    let claimed = tokio::time::timeout(EVENT_LIMIT, claimer.claim(request))
        .await
        .expect("claim waited for a candidate row locked elsewhere")
        .unwrap();
    assert_eq!(
        claimed
            .iter()
            .map(|task| task.admission.id)
            .collect::<HashSet<_>>(),
        free
    );
    blocker.rollback().await.unwrap();
    let released = claimer.claim(claim(3)).await.unwrap();
    assert_eq!(released.len(), 1);
    assert_eq!(released[0].admission.id, held);
}

/// 队头连续多页都被其他事务锁住时，领取仍要按序拿到其后的空闲行，不能因窗口放大越过未尝试的键。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or MySQL)"]
async fn a_claim_reaches_free_candidates_behind_a_long_run_of_locked_rows() {
    let fixture = crate::support::row_lock_fixture().await;
    let mut ids = Vec::new();
    for _ in 0..70 {
        ids.push(fixture.store.admit(admission()).await.unwrap());
    }
    ids.sort_by_key(|id| id.to_string());
    let (held, free) = ids.split_at(64);
    // 与领取者相同：MySQL REPEATABLE READ 的 IN 范围加锁会连带锁住其后的空闲行。
    let isolation = (fixture.database.get_database_backend() == DbBackend::MySql)
        .then_some(IsolationLevel::ReadCommitted);
    let locker = connect(&fixture.url).await;
    #[allow(clippy::disallowed_methods)]
    let blocker = locker.begin_with_config(isolation, None).await.unwrap();
    let lock = Query::select()
        .column("id")
        .from("kxed_task_records")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").is_in(held.iter().map(ToString::to_string)))
        .lock_exclusive()
        .to_owned();
    assert_eq!(blocker.query_all(&lock).await.unwrap().len(), held.len());
    let claimer = fixture.reconnect().await;
    let mut request = claim(2);
    request.limit = 1;
    request.lease_for = UNTESTED_LEASE;
    let mut claimed = Vec::new();
    for _ in 0..3 {
        let batch = tokio::time::timeout(EVENT_LIMIT, claimer.claim(request.clone()))
            .await
            .expect("claim waited for candidate rows locked elsewhere")
            .unwrap();
        claimed.extend(batch.into_iter().map(|task| task.admission.id));
    }
    request.limit = 3;
    claimed.extend(
        claimer
            .claim(request)
            .await
            .unwrap()
            .into_iter()
            .map(|task| task.admission.id),
    );
    assert_eq!(claimed, free);
    blocker.rollback().await.unwrap();
}
