use super::super::support::{Fixture, admission, claim};
use super::{definition, graph_key, schedule, task_key};
use fred::interfaces::LuaInterface;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{
    CronAdvance, CronStore, GraphChildAdmission, GraphDefinition, GraphMapCheckpoint, GraphPhase,
    GraphStore, TaskCheckpoint, TaskStore, TaskStoreError,
};
use kxed_runtime::task::{ChildKey, TaskMode, TaskStatus};
use std::time::Duration;

const CORRUPT: TaskStoreError = TaskStoreError::CorruptRecord;

async fn raw(fixture: &Fixture, key: &str) -> (String, String) {
    fixture
        .client
        .eval(
            "return {redis.call('HGET', KEYS[1], 'm'), redis.call('HGET', KEYS[1], 'a')}",
            vec![key.to_owned()],
            Vec::<String>::new(),
        )
        .await
        .unwrap()
}

async fn snapshot(fixture: &Fixture, keys: &[&str]) -> Vec<(String, String)> {
    let mut hashes = Vec::with_capacity(keys.len());
    for key in keys {
        hashes.push(raw(fixture, key).await);
    }
    hashes
}

async fn damage(fixture: &Fixture, key: &str, audit: &str) {
    let _: i64 = fixture
        .client
        .eval(
            "return redis.call('HSET', KEYS[1], 'a', ARGV[1])",
            vec![key.to_owned()],
            vec![audit.to_owned()],
        )
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn corrupt_task_audit_rejects_every_task_write_and_keeps_the_record() {
    for corruption in ["{", "7"] {
        let fixture = Fixture::new().await;
        let retention = Duration::from_secs(5);
        let task = admission();
        fixture.store.admit(task.clone()).await.unwrap();
        let claimed = fixture.store.claim(claim(1)).await.unwrap().pop().unwrap();
        let lease = claimed.lease.unwrap();
        let key = task_key(&fixture, task.id);
        damage(&fixture, &key, corruption).await;
        let before = raw(&fixture, &key).await;
        let checkpoint = TaskCheckpoint {
            input: "next".into(),
            due_unix_ms: 0,
            status: TaskStatus::Running,
            attempt: 0,
            sequence: 1,
        };
        let checkpointed = fixture.store.checkpoint(lease, checkpoint).await;
        assert_eq!(checkpointed, Err(CORRUPT), "{corruption}");
        assert_eq!(fixture.store.release(lease).await, Err(CORRUPT));
        let done = TaskStatus::Succeeded;
        let finished = fixture.store.finish(lease, done, "done".into(), retention);
        assert_eq!(finished.await, Err(CORRUPT), "{corruption}");
        let cancelled = fixture
            .store
            .cancel(task.id, "cancelled".into(), retention, Actor::system())
            .await;
        assert_eq!(cancelled, Err(CORRUPT), "{corruption}");
        assert_eq!(raw(&fixture, &key).await, before, "{corruption}");
        let stored = fixture.store.get(task.id).await.unwrap().unwrap();
        assert_eq!(stored.status, TaskStatus::Running);
        assert_eq!(stored.lease, Some(lease));
        assert_eq!(stored.admission.input, task.input);
        assert!(stored.result.is_none());

        let queued = admission();
        fixture.store.admit(queued.clone()).await.unwrap();
        let key = task_key(&fixture, queued.id);
        damage(&fixture, &key, corruption).await;
        let before = raw(&fixture, &key).await;
        let claimed = fixture.store.claim(claim(2)).await.unwrap();
        assert!(claimed.is_empty(), "{corruption}");
        assert_eq!(raw(&fixture, &key).await, before, "{corruption}");
        let stored = fixture.store.get(queued.id).await.unwrap().unwrap();
        assert_eq!(stored.status, TaskStatus::Queued);
        assert_eq!(stored.lease, None);
        fixture.close().await;
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn corrupt_graph_or_root_audit_rejects_graph_writes_before_either_hash_changes() {
    let fixture = Fixture::new().await;
    let retention = Duration::from_secs(5);
    let root = admission();
    fixture.store.admit(root.clone()).await.unwrap();
    let claimed = fixture.store.claim(claim(1)).await.unwrap().pop().unwrap();
    let lease = claimed.lease.unwrap();
    let map_reduce = GraphDefinition {
        mode: TaskMode::MapReduce,
        ..definition()
    };
    let opened = fixture.store.open_graph(lease, map_reduce.clone()).await;
    assert!(opened.unwrap().is_some());
    let root_hash = task_key(&fixture, root.id);
    let graph_hash = graph_key(&fixture, lease);
    let keys = [root_hash.as_str(), graph_hash.as_str()];
    let (_, root_audit) = raw(&fixture, &root_hash).await;
    let (_, graph_audit) = raw(&fixture, &graph_hash).await;
    let mut task = admission();
    task.task_type = map_reduce.child_type.clone();
    let child = GraphChildAdmission {
        root: lease,
        ordinal: 0,
        key: ChildKey::new("0").unwrap(),
        task,
    };

    damage(&fixture, &graph_hash, "{").await;
    let before = snapshot(&fixture, &keys).await;
    let appended = fixture.store.append_graph_child(child.clone()).await;
    assert_eq!(appended, Err(CORRUPT));
    assert_eq!(fixture.store.seal_graph(lease, 0).await, Err(CORRUPT));
    assert_eq!(snapshot(&fixture, &keys).await, before);
    assert!(fixture.store.get(child.task.id).await.unwrap().is_none());

    damage(&fixture, &graph_hash, &graph_audit).await;
    assert!(fixture.store.seal_graph(lease, 0).await.unwrap());
    damage(&fixture, &root_hash, "7").await;
    let before = snapshot(&fixture, &keys).await;
    let reopened = fixture.store.open_graph(lease, map_reduce).await;
    assert_eq!(reopened.err(), Some(CORRUPT));
    let checkpoint = GraphMapCheckpoint {
        root: lease,
        emitted: 0,
        mapper_state: Some("mapper".into()),
    };
    let checkpointed = fixture.store.checkpoint_graph_map(checkpoint.clone());
    assert_eq!(checkpointed.await, Err(CORRUPT));
    assert_eq!(snapshot(&fixture, &keys).await, before);

    damage(&fixture, &root_hash, &root_audit).await;
    let checkpointed = fixture.store.checkpoint_graph_map(checkpoint);
    assert_eq!(checkpointed.await, Ok(true));
    damage(&fixture, &graph_hash, "7").await;
    let before = snapshot(&fixture, &keys).await;
    assert_eq!(fixture.store.begin_graph_reduce(lease).await, Err(CORRUPT));
    let failed = TaskStatus::Failed;
    let finished = fixture
        .store
        .finish(lease, failed, "failed".into(), retention);
    assert_eq!(finished.await, Err(CORRUPT));
    let cancelled = fixture
        .store
        .cancel(root.id, "cancelled".into(), retention, Actor::system())
        .await;
    assert_eq!(cancelled, Err(CORRUPT));
    assert_eq!(snapshot(&fixture, &keys).await, before);
    let progress = fixture.store.graph_progress(lease).await.unwrap().unwrap();
    assert_eq!(progress.graph.phase, GraphPhase::Waiting);
    let stored = fixture.store.get(root.id).await.unwrap().unwrap();
    assert_eq!(stored.status, TaskStatus::WaitingChildren);
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn corrupt_cron_audit_fails_reads_and_writes_and_keeps_the_schedule() {
    let fixture = Fixture::new().await;
    let retention = Duration::from_secs(5);
    let input = schedule(Actor::new("admin", "42").unwrap());
    let first = fixture.store.register_cron(input.clone()).await.unwrap();
    let key = format!("{}:cron:{}", fixture.base(), input.id);
    let (_, intact) = raw(&fixture, &key).await;
    damage(&fixture, &key, "{").await;
    let before = raw(&fixture, &key).await;
    assert_eq!(fixture.store.get_cron(input.id).await.err(), Some(CORRUPT));
    let registered = fixture.store.register_cron(input.clone()).await;
    assert_eq!(registered.err(), Some(CORRUPT));
    let mut task = admission();
    task.actor = Actor::cron();
    let due = first.next_due_unix_ms.unwrap();
    let advance = CronAdvance {
        id: input.id,
        incarnation: first.incarnation,
        scheduled_unix_ms: due,
        next_due_unix_ms: Some(due + 60_000),
        task: task.clone(),
        retention,
        admit: true,
    };
    assert_eq!(fixture.store.advance_cron(advance).await, Err(CORRUPT));
    assert!(fixture.store.get(task.id).await.unwrap().is_none());
    let cancelled = fixture
        .store
        .cancel_cron(input.id, first.incarnation, retention, Actor::system())
        .await;
    assert_eq!(cancelled, Err(CORRUPT));
    assert_eq!(raw(&fixture, &key).await, before);

    damage(&fixture, &key, &intact).await;
    assert!(
        fixture
            .store
            .cancel_cron(input.id, first.incarnation, retention, Actor::system())
            .await
            .unwrap()
    );
    damage(&fixture, &key, "7").await;
    let before = raw(&fixture, &key).await;
    let restored = fixture.store.register_cron(input).await;
    assert_eq!(restored.err(), Some(CORRUPT));
    assert_eq!(raw(&fixture, &key).await, before);
    fixture.close().await;
}
