use super::support::{Fixture, admission, claim, until_async};
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_core::testing::UNTESTED_LEASE;
use kxed_runtime::task::TaskStatus;
use kxed_runtime::task::storage::{
    CronStore, RedisTaskStore, TaskCheckpoint, TaskStore, TaskStoreError,
};
use std::time::Duration;

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn idempotency_is_atomic_and_namespaces_are_case_sensitive() {
    let fixture = Fixture::new().await;
    let other = fixture.reconnect().await;
    let mut task = admission();
    task.idempotency = Some([1; 32]);
    let mut duplicate = task.clone();
    duplicate.id = admission().id;
    let (left, right) = tokio::join!(fixture.store.admit(task.clone()), other.admit(duplicate));
    assert_eq!(left.unwrap(), right.unwrap());
    let id = left.unwrap();
    assert_eq!(
        fixture
            .store
            .get(id)
            .await
            .unwrap()
            .unwrap()
            .admission
            .input,
        task.input
    );
    task.fingerprint = [2; 32];
    assert_eq!(
        other.admit(task.clone()).await,
        Err(TaskStoreError::IdempotencyConflict)
    );
    let mut separate = fixture.config.clone();
    separate.namespace = separate.namespace.to_ascii_uppercase();
    let separate = RedisTaskStore::connect(separate).await.unwrap();
    assert!(separate.get(id).await.unwrap().is_none());
    separate.close().await.unwrap();
    other.close().await.unwrap();
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn lease_takeover_fences_every_write_and_preserves_checkpoint() {
    let fixture = Fixture::new().await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let mut request = claim(1);
    request.lease_for = UNTESTED_LEASE;
    let prior = fixture
        .store
        .claim(request)
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    let checkpoint = TaskCheckpoint {
        input: Bytes::from_static(b"checkpoint"),
        due_unix_ms: 0,
        status: TaskStatus::Mapping,
        attempt: 0,
        sequence: 1,
    };
    assert!(
        fixture
            .store
            .checkpoint(prior, checkpoint.clone())
            .await
            .unwrap()
    );
    let observed = fixture.store.observe_lease(prior).await.unwrap().unwrap();
    assert_eq!(observed.checkpoint.input, checkpoint.input);
    assert!(observed.remaining <= UNTESTED_LEASE);
    assert!(
        fixture
            .store
            .renew(prior, Duration::from_millis(1))
            .await
            .unwrap()
    );
    let mut taken = None;
    until_async(async || {
        taken = fixture.store.claim(claim(2)).await.unwrap().pop();
        taken.is_some()
    })
    .await;
    let current = taken.unwrap();
    assert_eq!(current.admission.input, checkpoint.input);
    let current = current.lease.unwrap();
    assert_eq!(current.generation, prior.generation + 1);
    assert!(
        !fixture
            .store
            .renew(prior, Duration::from_secs(1))
            .await
            .unwrap()
    );
    assert!(!fixture.store.checkpoint(prior, checkpoint).await.unwrap());
    assert!(!fixture.store.release(prior).await.unwrap());
    assert!(
        !fixture
            .store
            .finish(
                prior,
                TaskStatus::Succeeded,
                "stale".into(),
                Duration::from_secs(1)
            )
            .await
            .unwrap()
    );
    assert!(fixture.store.observe_lease(prior).await.unwrap().is_none());
    assert!(
        fixture
            .store
            .renew(current, Duration::from_secs(1))
            .await
            .unwrap()
    );
    assert!(
        fixture
            .store
            .finish(
                current,
                TaskStatus::Succeeded,
                "done".into(),
                Duration::from_secs(1)
            )
            .await
            .unwrap()
    );
    assert_eq!(
        fixture
            .store
            .inspect(task.id)
            .await
            .unwrap()
            .found()
            .unwrap()
            .result,
        Some("done".into())
    );
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn declarations_due_time_and_competing_claimers_have_no_duplicates() {
    let fixture = Fixture::new().await;
    let other = fixture.reconnect().await;
    let mut delayed = admission();
    delayed.due_unix_ms = fixture.store.clock_unix_ms().await.unwrap() + 60_000;
    delayed.scheduled = true;
    fixture.store.admit(delayed.clone()).await.unwrap();
    let mut unknown = admission();
    unknown.task_type.version += 1;
    fixture.store.admit(unknown.clone()).await.unwrap();
    for _ in 0..96 {
        fixture.store.admit(admission()).await.unwrap();
    }
    let (left, right) = tokio::join!(fixture.store.claim(claim(1)), other.claim(claim(2)));
    let ids: Vec<_> = left
        .unwrap()
        .into_iter()
        .chain(right.unwrap())
        .map(|record| record.admission.id)
        .collect();
    assert_eq!(ids.len(), 96);
    assert_eq!(
        ids.iter().collect::<std::collections::HashSet<_>>().len(),
        96
    );
    assert!(!ids.contains(&delayed.id));
    assert!(!ids.contains(&unknown.id));
    assert_eq!(
        fixture
            .store
            .cancel(
                delayed.id,
                "cancelled".into(),
                Duration::from_secs(1),
                Actor::system()
            )
            .await
            .unwrap(),
        Some(TaskStatus::Cancelled)
    );
    other.close().await.unwrap();
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn release_retention_reuse_and_script_cache_reload_preserve_fencing() {
    use fred::interfaces::LuaInterface;
    let fixture = Fixture::new().await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let first = fixture
        .store
        .claim(claim(1))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    assert!(fixture.store.release(first).await.unwrap());
    let second = fixture
        .store
        .claim(claim(2))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    assert!(second.generation > first.generation);
    assert!(
        fixture
            .store
            .finish(
                second,
                TaskStatus::Failed,
                "failure".into(),
                Duration::from_millis(1)
            )
            .await
            .unwrap()
    );
    until_async(async || fixture.store.get(task.id).await.unwrap().is_none()).await;
    fixture.client.script_flush(false).await.unwrap();
    assert_eq!(fixture.store.admit(task.clone()).await.unwrap(), task.id);
    let fresh = fixture
        .store
        .claim(claim(2))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    assert_ne!(fresh.incarnation, second.incarnation);
    assert!(
        !fixture
            .store
            .finish(
                second,
                TaskStatus::Succeeded,
                "stale".into(),
                Duration::from_secs(1)
            )
            .await
            .unwrap()
    );
    fixture
        .store
        .cancel(
            task.id,
            "cancelled".into(),
            Duration::from_millis(1),
            Actor::system(),
        )
        .await
        .unwrap();
    until_async(async || fixture.store.prune(1, Duration::ZERO).await.unwrap() == 1).await;
    fixture.close().await;
}
