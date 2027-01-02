use super::service_support::UNTESTED_LEASE;
use super::support::{DatabaseFixture, TemporaryDatabase, admission, claim, connect, declaration};
use kxed_core::audit::ActorIdKind;
use kxed_runtime::task::TaskStatus;
use kxed_runtime::task::storage::{
    ClaimLimit, Exclusive, ExclusivePolicy, SqlTaskStore, TaskClaim, TaskStore, TaskTables,
};
use std::time::Duration;

async fn two_tables() -> (Option<TemporaryDatabase>, DatabaseFixture, SqlTaskStore) {
    let (temp, fixture) = if let Ok(url) = std::env::var("KXED_TEST_TASK_DATABASE_URL") {
        let admin = connect(&url).await;
        let temp = TemporaryDatabase::database(&admin, &url, "kxed_scope").await;
        admin.close().await.unwrap();
        let fixture = DatabaseFixture::at(temp.url.clone(), tempfile::tempdir().unwrap()).await;
        (Some(temp), fixture)
    } else {
        (None, DatabaseFixture::new().await)
    };
    let names = TaskTables::with_prefix("alternate").unwrap();
    SqlTaskStore::migrate_with_tables(&fixture.database, ActorIdKind::BigInt, &names)
        .await
        .unwrap();
    let second = fixture.store.clone().with_tables(names).unwrap();
    (temp, fixture, second)
}

#[tokio::test]
async fn cloned_stores_route_concurrent_admissions_to_their_own_tables() {
    let (_database, fixture, second) = two_tables().await;
    let first = &fixture.store;
    let (a, b) = tokio::join!(biased; first.admit(admission()), second.admit(admission()));
    let (a, b) = (a.unwrap(), b.unwrap());
    for (store, own, other) in [(first, a, b), (&second, b, a)] {
        assert!(store.get(own).await.unwrap().is_some());
        assert!(store.get(other).await.unwrap().is_none());
    }
}

#[tokio::test]
async fn cloned_stores_return_leases_to_the_tables_that_issued_them() {
    let (_database, fixture, second) = two_tables().await;
    let first = &fixture.store;
    for store in [first, &second] {
        store.admit(admission()).await.unwrap();
    }
    let a = first.claim(claim(1)).await.unwrap()[0].lease.unwrap();
    let b = second.claim(claim(1)).await.unwrap()[0].lease.unwrap();
    let results = tokio::join!(biased; first.release(a), second.release(b));
    assert_eq!(results, (Ok(true), Ok(true)));
    for (store, lease) in [(first, a), (&second, b)] {
        let next = store.claim(claim(2)).await.unwrap();
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].admission.id, lease.id);
    }
}

fn request(owner: u8, slot: bool) -> TaskClaim {
    let mut request = claim(owner);
    request.lease_for = UNTESTED_LEASE;
    if slot {
        request.limits.push(ClaimLimit {
            group: declaration().kind,
            declarations: vec![declaration()],
            rate: None,
            global_concurrency: Some(1),
        });
    }
    request
}

async fn verify_ownership(slot: bool) {
    let fixture = DatabaseFixture::new().await;
    let store = &fixture.store;
    let other = fixture.reconnect().await;
    for _ in 0..2 {
        let task = if slot { admission() } else { keyed() };
        store.admit(task).await.unwrap();
    }
    let first = store.claim(request(1, slot)).await.unwrap();
    assert_eq!(first.len(), 1);
    let current = first[0].lease.unwrap();
    assert!(other.claim(request(2, slot)).await.unwrap().is_empty());
    for field in 0..3 {
        let mut stale = current;
        match field {
            0 => stale.owner[0] ^= 1,
            1 => stale.incarnation[0] ^= 1,
            _ => stale.generation += 1,
        }
        for operation in ["release", "renew", "finish"] {
            let result = match operation {
                "release" => store.release(stale).await,
                "renew" => store.renew(stale, UNTESTED_LEASE).await,
                _ => {
                    store
                        .finish(
                            stale,
                            TaskStatus::Succeeded,
                            "ignored".into(),
                            Duration::from_secs(60),
                        )
                        .await
                }
            };
            assert_eq!(result, Ok(false), "{field}/{operation}");
            assert!(
                other.claim(request(2, slot)).await.unwrap().is_empty(),
                "{field}/{operation}"
            );
        }
    }
    assert!(store.renew(current, UNTESTED_LEASE).await.unwrap());
    assert!(
        store
            .finish(
                current,
                TaskStatus::Succeeded,
                "done".into(),
                Duration::from_secs(60)
            )
            .await
            .unwrap()
    );
    let next = other.claim(request(2, slot)).await.unwrap();
    assert_eq!(next.len(), 1);
    assert_ne!(next[0].admission.id, current.id);
    other.close().await.unwrap();
}

#[tokio::test]
async fn rejected_leases_cannot_free_an_exclusive_key() {
    Box::pin(verify_ownership(false)).await;
}

#[tokio::test]
async fn rejected_leases_cannot_free_a_global_slot() {
    Box::pin(verify_ownership(true)).await;
}

fn keyed() -> kxed_runtime::task::storage::TaskAdmission {
    let mut task = admission();
    task.exclusive = Some(Exclusive::new("same", ExclusivePolicy::Queue).unwrap());
    task
}

#[tokio::test]
async fn identical_task_ids_keep_independent_holds_under_each_prefix() {
    let (_database, fixture, second) = two_tables().await;
    let first = &fixture.store;
    let task = keyed();
    let mut held = Vec::new();
    for store in [first, &second] {
        store.admit(task.clone()).await.unwrap();
        held.push(
            store.claim(request(1, false)).await.unwrap()[0]
                .lease
                .unwrap(),
        );
        store.admit(keyed()).await.unwrap();
    }
    assert_ne!(held[0].incarnation, held[1].incarnation);
    for (store, lease) in [first, &second].into_iter().zip(held) {
        let same = store.clone().with_tables(store.tables().clone()).unwrap();
        assert!(same.renew(lease, UNTESTED_LEASE).await.unwrap());
        assert!(
            same.finish(
                lease,
                TaskStatus::Succeeded,
                "done".into(),
                Duration::from_secs(60)
            )
            .await
            .unwrap()
        );
        assert_eq!(store.claim(request(2, false)).await.unwrap().len(), 1);
    }
}

async fn verify_reused_id(slot: bool) {
    let fixture = DatabaseFixture::new().await;
    let store = &fixture.store;
    let other = fixture.reconnect().await;
    let task = if slot { admission() } else { keyed() };
    store.admit(task.clone()).await.unwrap();
    let old = store.claim(request(1, slot)).await.unwrap()[0]
        .lease
        .unwrap();
    if slot {
        assert!(store.renew(old, Duration::from_millis(1)).await.unwrap());
    }
    other
        .cancel(
            old.id,
            "retired".into(),
            Duration::from_millis(1),
            kxed_core::audit::Actor::system(),
        )
        .await
        .unwrap();
    super::service_support::until_async(async || store.get(old.id).await.unwrap().is_none()).await;
    other.admit(task).await.unwrap();
    let live = other.claim(request(1, slot)).await.unwrap()[0]
        .lease
        .unwrap();
    assert_eq!(
        (live.id, live.owner, live.generation),
        (old.id, old.owner, old.generation)
    );
    assert_ne!(live.incarnation, old.incarnation);
    other
        .admit(if slot { admission() } else { keyed() })
        .await
        .unwrap();
    assert_eq!(store.release(old).await, Ok(false));
    assert!(store.claim(request(2, slot)).await.unwrap().is_empty());
    assert!(other.renew(live, UNTESTED_LEASE).await.unwrap());
    other.close().await.unwrap();
}

#[tokio::test]
async fn old_holders_cannot_free_the_exclusive_key_of_a_reused_id() {
    Box::pin(verify_reused_id(false)).await;
}

#[tokio::test]
async fn old_holders_cannot_free_the_global_slot_of_a_reused_id() {
    Box::pin(verify_reused_id(true)).await;
}
