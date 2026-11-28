use super::super::support::{admission, claim, Fixture};
use super::{audit, creator, definition, forget, graph_key, pair, task_key};
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{
    GraphAppendOutcome, GraphChildAdmission, GraphDefinition, GraphMapCheckpoint, GraphStore,
    TaskStore, TaskStoreError,
};
use kxed_runtime::task::{ChildKey, TaskMode, TaskStatus};
use serde_json::{json, Value};
use std::time::Duration;

/// 标记值不会由脚本写出，操作后仍是标记值的 hash 就是这次没有写入的 hash，判断不依赖时钟前进。
const MARK: &str = "local a = cjson.decode(redis.call('HGET', KEYS[1], 'a')); a.ua, a.ub = '0', {'0', 'marker'}; return redis.call('HSET', KEYS[1], 'a', cjson.encode(a))";

async fn mark(fixture: &Fixture, keys: &[&str]) {
    for key in keys {
        forget(fixture, key, MARK).await;
    }
}

async fn updaters(fixture: &Fixture, keys: &[&str]) -> Vec<Option<Value>> {
    let mut written = Vec::with_capacity(keys.len());
    for key in keys {
        let stamped = audit(fixture, key).await;
        if stamped["ua"] == "0" {
            assert_eq!(stamped["ub"], json!(["0", "marker"]), "{key}");
            written.push(None);
        } else {
            written.push(Some(stamped["ub"].clone()));
        }
    }
    written
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn graph_children_keep_their_own_actor_and_each_phase_stamps_its_hashes() {
    let fixture = Fixture::new().await;
    let submitter = Actor::new("admin", "42").unwrap();
    let operator = Actor::new("ops", "7").unwrap();
    let by_root = Some(pair(&submitter));
    let map_reduce = GraphDefinition {
        mode: TaskMode::MapReduce,
        ..definition()
    };
    let mut root = admission();
    root.actor = submitter.clone();
    fixture.store.admit(root.clone()).await.unwrap();
    let claimed = fixture.store.claim(claim(1)).await.unwrap().pop().unwrap();
    let lease = claimed.lease.unwrap();
    let root_hash = task_key(&fixture, root.id);
    let graph_hash = graph_key(&fixture, lease);
    let keys = [root_hash.as_str(), graph_hash.as_str()];
    let neither: [Option<Value>; 2] = [None, None];

    mark(&fixture, &keys[..1]).await;
    let opened = fixture.store.open_graph(lease, map_reduce.clone()).await;
    assert!(opened.unwrap().is_some());
    assert_eq!(
        updaters(&fixture, &keys[..1]).await,
        std::slice::from_ref(&by_root)
    );
    let created = audit(&fixture, &graph_hash).await;
    assert_eq!(created["cb"], pair(&submitter));
    assert_eq!(created["ub"], pair(&submitter));
    assert_eq!(created["ua"], created["ca"]);

    let mut task = admission();
    task.task_type = map_reduce.child_type.clone();
    task.actor = operator.clone();
    let child = GraphChildAdmission {
        root: lease,
        ordinal: 0,
        key: ChildKey::new("0").unwrap(),
        task,
    };
    let mut unstampable = child.clone();
    unstampable.task.actor = Actor::new("admin", "not-a-number").unwrap();
    mark(&fixture, &keys).await;
    let rejected = fixture.store.append_graph_child(unstampable).await;
    assert_eq!(rejected, Err(TaskStoreError::InvalidRecord));
    assert_eq!(updaters(&fixture, &keys).await, neither);
    assert!(fixture.store.get(child.task.id).await.unwrap().is_none());
    let appended = fixture.store.append_graph_child(child.clone()).await;
    assert_eq!(appended, Ok(GraphAppendOutcome::Inserted));
    assert_eq!(updaters(&fixture, &keys).await, [None, by_root.clone()]);
    let child_hash = task_key(&fixture, child.task.id);
    assert_eq!(creator(&fixture, &child_hash).await, pair(&operator));
    let inserted = audit(&fixture, &child_hash).await;
    assert_eq!(inserted["ub"], pair(&operator));
    assert_eq!(inserted["ua"], inserted["ca"]);
    let stored = fixture.store.get(child.task.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, operator);

    mark(&fixture, &keys).await;
    let replayed = fixture.store.append_graph_child(child.clone()).await;
    assert_eq!(replayed, Ok(GraphAppendOutcome::Existing));
    assert_eq!(updaters(&fixture, &keys).await, neither);

    mark(&fixture, &keys).await;
    let reopened = fixture.store.open_graph(lease, map_reduce.clone()).await;
    assert!(reopened.unwrap().is_some());
    assert_eq!(updaters(&fixture, &keys).await, [by_root.clone(), None]);

    mark(&fixture, &keys).await;
    assert!(fixture.store.seal_graph(lease, 1).await.unwrap());
    assert_eq!(updaters(&fixture, &keys).await, [None, by_root.clone()]);

    let checkpoint = GraphMapCheckpoint {
        root: lease,
        emitted: 1,
        mapper_state: Some("mapper".into()),
    };
    mark(&fixture, &keys).await;
    let checkpointed = fixture.store.checkpoint_graph_map(checkpoint.clone()).await;
    assert!(checkpointed.unwrap());
    let both = [by_root.clone(), by_root.clone()];
    assert_eq!(updaters(&fixture, &keys).await, both);
    mark(&fixture, &keys).await;
    let replayed = fixture.store.checkpoint_graph_map(checkpoint);
    assert_eq!(replayed.await, Ok(true));
    assert_eq!(updaters(&fixture, &keys).await, neither);

    let mut request = claim(2);
    request.declarations = vec![map_reduce.child_type.clone()];
    let running = fixture.store.claim(request).await.unwrap().pop().unwrap();
    assert_eq!(running.admission.actor, operator);
    let done = TaskStatus::Succeeded;
    let retention = Duration::from_secs(5);
    let child_lease = running.lease.unwrap();
    let finished = fixture
        .store
        .finish(child_lease, done, "child".into(), retention);
    assert!(finished.await.unwrap());
    assert_eq!(audit(&fixture, &child_hash).await["ub"], pair(&operator));

    mark(&fixture, &keys).await;
    assert!(fixture.store.begin_graph_reduce(lease).await.unwrap());
    assert_eq!(updaters(&fixture, &keys).await, both);

    mark(&fixture, &keys).await;
    let finished = fixture.store.finish(lease, done, "root".into(), retention);
    assert!(finished.await.unwrap());
    assert_eq!(updaters(&fixture, &keys).await, both);
    let closed = audit(&fixture, &graph_hash).await;
    assert_eq!(closed["ca"], created["ca"]);
    assert_eq!(closed["cb"], pair(&submitter));
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn cancel_records_the_caller_on_the_task_and_the_graph_it_closes() {
    let fixture = Fixture::new().await;
    let submitter = Actor::new("admin", "42").unwrap();
    let operator = Actor::new("ops", "7").unwrap();
    let retention = Duration::from_secs(5);
    let mut single = admission();
    single.actor = submitter.clone();
    fixture.store.admit(single.clone()).await.unwrap();
    let cancelled = fixture
        .store
        .cancel(single.id, "cancelled".into(), retention, operator.clone())
        .await;
    assert_eq!(cancelled, Ok(Some(TaskStatus::Cancelled)));
    let key = task_key(&fixture, single.id);
    assert_eq!(audit(&fixture, &key).await["ub"], pair(&operator));
    assert_eq!(creator(&fixture, &key).await, pair(&submitter));

    let mut root = admission();
    root.actor = submitter.clone();
    fixture.store.admit(root.clone()).await.unwrap();
    let claimed = fixture.store.claim(claim(1)).await.unwrap().pop().unwrap();
    let lease = claimed.lease.unwrap();
    let opened = fixture.store.open_graph(lease, definition()).await;
    assert!(opened.unwrap().is_some());
    let root_hash = task_key(&fixture, root.id);
    let graph_hash = graph_key(&fixture, lease);
    let keys = [root_hash.as_str(), graph_hash.as_str()];
    mark(&fixture, &keys).await;
    let cancelled = fixture
        .store
        .cancel(root.id, "cancelled".into(), retention, operator.clone())
        .await;
    assert_eq!(cancelled, Ok(Some(TaskStatus::Cancelled)));
    let by_operator = Some(pair(&operator));
    let both = [by_operator.clone(), by_operator];
    assert_eq!(updaters(&fixture, &keys).await, both);
    assert_eq!(audit(&fixture, &graph_hash).await["cb"], pair(&submitter));
    fixture.close().await;
}
