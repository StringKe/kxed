use super::support::{admission, claim, DatabaseFixture};
use kxed_task::storage::{StoredTask, TaskStore};
use kxed_task::TaskStatus;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DbBackend, TransactionTrait};
use std::collections::HashSet;
use std::time::Duration;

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
        assert!(fixture
            .store
            .renew(lease, Duration::from_secs(5))
            .await
            .unwrap());
    }
}

#[tokio::test]
async fn a_claim_skips_candidate_rows_locked_by_another_transaction() {
    let fixture = DatabaseFixture::new().await;
    if fixture.database.get_database_backend() == DbBackend::Sqlite {
        eprintln!("SKIP: SQLite serializes writers and has no row locks to skip");
        return;
    }
    let held = fixture.store.admit(admission()).await.unwrap();
    let mut free = HashSet::new();
    for _ in 0..3 {
        free.insert(fixture.store.admit(admission()).await.unwrap());
    }
    let blocker = fixture.database.begin().await.unwrap();
    let lock = Query::select()
        .column("id")
        .from("kxed_task_records")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(held.to_string()))
        .lock_exclusive()
        .to_owned();
    assert!(blocker.query_one(&lock).await.unwrap().is_some());
    let claimer = fixture.reconnect().await;
    let claimed = tokio::time::timeout(Duration::from_secs(2), claimer.claim(claim(2)))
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
