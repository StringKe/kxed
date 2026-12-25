use super::support::{Fixture, admission, claim, declaration};
use fred::interfaces::LuaInterface;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{
    CronAdmission, CronAdvance, CronStore, GraphDefinition, TaskCheckpoint, TaskLease, TaskStore,
    TaskStoreError,
};
use kxed_runtime::task::{TaskId, TaskMode, TaskStatus};
use serde_json::{Value, json};
use std::time::Duration;

mod corrupt;
mod graph;
mod kinds;
mod plugin;

async fn field(fixture: &Fixture, key: &str, name: &str) -> Option<Value> {
    let raw: Option<String> = fixture
        .client
        .eval(
            "return redis.call('HGET', KEYS[1], ARGV[1])",
            vec![key.to_owned()],
            vec![name.to_owned()],
        )
        .await
        .unwrap();
    raw.map(|raw| serde_json::from_str(&raw).unwrap())
}

async fn audit(fixture: &Fixture, key: &str) -> Value {
    field(fixture, key, "a").await.unwrap()
}

async fn creator(fixture: &Fixture, key: &str) -> Value {
    field(fixture, key, "m").await.unwrap()["cb"].clone()
}

async fn forget(fixture: &Fixture, key: &str, script: &str) {
    let _: i64 = fixture
        .client
        .eval(script, vec![key.to_owned()], Vec::<String>::new())
        .await
        .unwrap();
}

fn pair(actor: &Actor) -> Value {
    json!([actor.id().unwrap_or(""), actor.actor_type()])
}

fn micros(value: &Value) -> i64 {
    let text = value.as_str().unwrap();
    assert_eq!(text.len(), 16);
    text.parse().unwrap()
}

fn task_key(fixture: &Fixture, id: TaskId) -> String {
    format!("{}:task:{}", fixture.base(), id)
}

fn graph_key(fixture: &Fixture, root: TaskLease) -> String {
    let incarnation = const_hex::encode(root.incarnation);
    format!("{}:graph:{}:{incarnation}", fixture.base(), root.id)
}

fn schedule(actor: Actor) -> CronAdmission {
    CronAdmission {
        id: uuid::Uuid::new_v4().simple().to_string().parse().unwrap(),
        task_type: declaration(),
        input: "cron-input".into(),
        fingerprint: [5; 32],
        first_due_unix_ms: 0,
        actor,
    }
}

fn definition() -> GraphDefinition {
    let mut child_type = declaration();
    child_type.kind += 1;
    GraphDefinition {
        mode: TaskMode::Map,
        child_type,
        child_result_bytes: 64,
        max_children: 16,
        max_bytes: 1_048_576,
        max_in_flight: 2,
        reorder_window: 2,
        cancelled_child_result: "cancelled".into(),
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn task_audit_records_submitter_scheduler_and_creator_copies() {
    let fixture = Fixture::new().await;
    let submitter = Actor::new("admin", "42").unwrap();
    let scheduler = pair(&Actor::scheduler());
    let mut task = admission();
    task.actor = submitter.clone();
    let key = task_key(&fixture, task.id);
    let before = fixture.store.clock_unix_ms().await.unwrap();
    fixture.store.admit(task.clone()).await.unwrap();
    let after = fixture.store.clock_unix_ms().await.unwrap();
    assert_eq!(creator(&fixture, &key).await, json!(["42", "admin"]));
    let admitted = audit(&fixture, &key).await;
    let created = micros(&admitted["ca"]);
    assert!(before * 1000 <= created && created < (after + 1) * 1000);
    assert_eq!(admitted["ua"], admitted["ca"]);
    assert_eq!(admitted["ub"], pair(&submitter));
    let stored = fixture.store.get(task.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, submitter);
    let claimed = fixture.store.claim(claim(1)).await.unwrap().pop().unwrap();
    assert_eq!(claimed.admission.actor, submitter);
    let lease = claimed.lease.unwrap();
    let leased = audit(&fixture, &key).await;
    assert_eq!(leased["ub"], scheduler);
    assert_eq!(leased["ca"], admitted["ca"]);
    assert!(
        fixture
            .store
            .renew(lease, Duration::from_secs(5))
            .await
            .unwrap()
    );
    assert_eq!(audit(&fixture, &key).await, leased);
    let checkpoint = TaskCheckpoint {
        input: task.input.clone(),
        due_unix_ms: 0,
        status: TaskStatus::Running,
        attempt: 0,
        sequence: 1,
    };
    assert!(fixture.store.checkpoint(lease, checkpoint).await.unwrap());
    assert_eq!(audit(&fixture, &key).await["ub"], pair(&submitter));
    assert!(fixture.store.release(lease).await.unwrap());
    assert_eq!(audit(&fixture, &key).await["ub"], scheduler);
    let lease = fixture.store.claim(claim(1)).await.unwrap().pop().unwrap();
    let lease = lease.lease.unwrap();
    let done = TaskStatus::Succeeded;
    let retention = Duration::from_secs(5);
    assert!(
        fixture
            .store
            .finish(lease, done, "done".into(), retention)
            .await
            .unwrap()
    );
    let finished = audit(&fixture, &key).await;
    assert_eq!(finished["ub"], pair(&submitter));
    assert_eq!(finished["ca"], admitted["ca"]);
    assert!(micros(&finished["ua"]) > created);
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn cron_audit_records_registrant_occurrence_soft_delete_and_restore() {
    let fixture = Fixture::new().await;
    let registrant = Actor::new("admin", "42").unwrap();
    let operator = Actor::new("ops", "7").unwrap();
    let input = schedule(registrant.clone());
    let key = format!("{}:cron:{}", fixture.base(), input.id);
    let first = fixture.store.register_cron(input.clone()).await.unwrap();
    assert_eq!(first.admission.actor, registrant);
    let registered = audit(&fixture, &key).await;
    assert_eq!(registered["cb"], pair(&registrant));
    assert_eq!(registered["ub"], pair(&registrant));
    assert_eq!(registered["ua"], registered["ca"]);
    let mut task = admission();
    task.actor = Actor::cron();
    let advance = CronAdvance {
        id: input.id,
        incarnation: first.incarnation,
        scheduled_unix_ms: first.next_due_unix_ms.unwrap(),
        next_due_unix_ms: Some(first.next_due_unix_ms.unwrap() + 60_000),
        task: task.clone(),
        retention: Duration::from_secs(5),
        admit: true,
    };
    assert!(fixture.store.advance_cron(advance).await.unwrap());
    let occurrence = task_key(&fixture, task.id);
    assert_eq!(creator(&fixture, &occurrence).await, pair(&Actor::cron()));
    assert_eq!(
        audit(&fixture, &occurrence).await["ub"],
        pair(&Actor::cron())
    );
    let stored = fixture.store.get(task.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, Actor::cron());
    let advanced = audit(&fixture, &key).await;
    assert_eq!(advanced["ub"], pair(&Actor::cron()));
    assert_eq!(advanced["cb"], pair(&registrant));
    let retention = Duration::from_secs(5);
    assert!(
        fixture
            .store
            .cancel_cron(input.id, first.incarnation, retention, operator.clone())
            .await
            .unwrap()
    );
    let cancelled = audit(&fixture, &key).await;
    assert_eq!(cancelled["ub"], pair(&operator));
    assert_eq!(cancelled["db"], pair(&operator));
    assert_eq!(cancelled["da"], cancelled["ua"]);
    assert_eq!(cancelled["ca"], registered["ca"]);
    let returning = Actor::new("admin", "43").unwrap();
    let second = fixture
        .store
        .register_cron(CronAdmission {
            actor: returning.clone(),
            ..input
        })
        .await
        .unwrap();
    assert_ne!(second.incarnation, first.incarnation);
    assert_eq!(second.admission.actor, registrant);
    let restored = audit(&fixture, &key).await;
    assert_eq!(restored["ca"], registered["ca"]);
    assert_eq!(restored["cb"], pair(&registrant));
    assert_eq!(restored["ub"], pair(&returning));
    assert!(restored.get("da").is_none() && restored.get("db").is_none());
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn bigint_subject_round_trips_exactly_and_unstampable_actor_writes_nothing() {
    let fixture = Fixture::new().await;
    let mut task = admission();
    task.actor = Actor::new("admin", "9007199254740993").unwrap();
    fixture.store.admit(task.clone()).await.unwrap();
    let claimed = fixture.store.claim(claim(1)).await.unwrap().pop().unwrap();
    assert_eq!(claimed.admission.actor, task.actor);
    let key = task_key(&fixture, task.id);
    let expected = json!(["9007199254740993", "admin"]);
    assert_eq!(creator(&fixture, &key).await, expected);
    let mut rejected = admission();
    rejected.actor = Actor::new("admin", "not-a-number").unwrap();
    let admitted = fixture.store.admit(rejected.clone()).await;
    assert_eq!(admitted, Err(TaskStoreError::InvalidRecord));
    assert!(fixture.store.get(rejected.id).await.unwrap().is_none());
    let padded = Actor::new("admin", "007").unwrap();
    let cancelled = fixture
        .store
        .cancel(task.id, "cancelled".into(), Duration::from_secs(5), padded)
        .await;
    assert_eq!(cancelled, Err(TaskStoreError::InvalidRecord));
    let stored = fixture.store.get(task.id).await.unwrap().unwrap();
    assert_eq!(stored.status, TaskStatus::Running);
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn records_without_actor_fields_run_as_system() {
    let fixture = Fixture::new().await;
    let mut task = admission();
    task.actor = Actor::new("admin", "42").unwrap();
    fixture.store.admit(task.clone()).await.unwrap();
    let key = task_key(&fixture, task.id);
    forget(&fixture, &key, "local m = cjson.decode(redis.call('HGET', KEYS[1], 'm')); m.cb = nil; redis.call('HSET', KEYS[1], 'm', cjson.encode(m)); return redis.call('HDEL', KEYS[1], 'a')").await;
    let stored = fixture.store.get(task.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, Actor::system());
    let claimed = fixture.store.claim(claim(1)).await.unwrap().pop().unwrap();
    assert_eq!(claimed.admission.actor, Actor::system());
    let done = TaskStatus::Succeeded;
    let retention = Duration::from_secs(5);
    assert!(
        fixture
            .store
            .finish(claimed.lease.unwrap(), done, "done".into(), retention)
            .await
            .unwrap()
    );
    assert_eq!(creator(&fixture, &key).await, Value::Null);
    let finished = audit(&fixture, &key).await;
    assert!(finished.get("ca").is_none() && finished.get("ub").is_none());
    let input = schedule(Actor::new("admin", "42").unwrap());
    fixture.store.register_cron(input.clone()).await.unwrap();
    let cron = format!("{}:cron:{}", fixture.base(), input.id);
    forget(&fixture, &cron, "return redis.call('HDEL', KEYS[1], 'a')").await;
    let stored = fixture.store.get_cron(input.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, Actor::system());
    fixture.close().await;
}
