use crate::task::storage::sql::SqlTaskStore;
use crate::task::storage::{
    Exclusive, ExclusivePolicy, StoredTaskType, TaskAdmission, TaskClaim, TaskStore,
};
use crate::task::TaskId;
use bytes::Bytes;
use kxed_core::audit::{Actor, ActorIdKind};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectOptions, ConnectionTrait, Database};
use std::time::Duration;

const LEASE: Duration = Duration::from_secs(30);

fn task_type() -> StoredTaskType {
    StoredTaskType {
        kind: 100,
        name: "exclusive_renew_test".into(),
        version: 1,
    }
}

fn keyed(key: &str) -> TaskAdmission {
    TaskAdmission {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        task_type: task_type(),
        input: Bytes::from_static(b"input"),
        due_unix_ms: 0,
        scheduled: false,
        idempotency: None,
        fingerprint: *blake3::hash(b"input").as_bytes(),
        actor: Actor::system(),
        priority: crate::task::TaskPriority::Normal,
        trace: None,
        exclusive: Some(Exclusive::new(key, ExclusivePolicy::Queue).unwrap()),
        unique: None,
    }
}

async fn store(directory: &tempfile::TempDir) -> SqlTaskStore {
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let mut options = ConnectOptions::new(url);
    options.max_connections(2).sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    SqlTaskStore::migrate(&database, ActorIdKind::BigInt)
        .await
        .unwrap();
    SqlTaskStore::new(database, "kxed", ActorIdKind::BigInt)
        .await
        .unwrap()
}

/// 互斥占用先于租约到期并被同键新记录接管后，原持有者续租返回 `false`，促使执行端撤销本地运行以维持同键互斥。
#[tokio::test]
async fn renewing_a_lease_whose_exclusive_key_was_taken_reports_the_lease_lost() {
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory).await;
    let task = keyed("account:9");
    store.admit(task.clone()).await.unwrap();
    let claim = TaskClaim {
        owner: [1; 16],
        declarations: vec![task_type()],
        limit: 1,
        lease_for: LEASE,
        limits: Vec::new(),
    };
    let claimed = store.claim_rounds(claim).await.unwrap();
    let lease = claimed.tasks[0].lease.unwrap();
    assert!(store.renew(lease, LEASE).await.unwrap());

    let taken = Query::update()
        .table(store.control_table())
        .value("payload", TaskId::from_bytes([7; 16]).to_string())
        .and_where(Expr::col("name").eq("account:9"))
        .to_owned();
    store.database.execute(&taken).await.unwrap();
    assert!(!store.renew(lease, LEASE).await.unwrap());
}

async fn unkeyed_lease(store: &SqlTaskStore) -> crate::task::storage::TaskLease {
    let mut task = keyed("deferred");
    task.exclusive = None;
    store.admit(task).await.unwrap();
    claim_one(store).await
}

async fn claim_one(store: &SqlTaskStore) -> crate::task::storage::TaskLease {
    store
        .claim(TaskClaim {
            owner: [2; 16],
            declarations: vec![task_type()],
            limit: 1,
            lease_for: LEASE,
            limits: Vec::new(),
        })
        .await
        .unwrap()[0]
        .lease
        .unwrap()
}

async fn expire(store: &SqlTaskStore, id: TaskId) {
    let statement = Query::update()
        .table(store.records_table())
        .value("lease_until", 1_i64)
        .cond_where(store.by_id(id))
        .to_owned();
    assert_eq!(
        store
            .database
            .execute(&statement)
            .await
            .unwrap()
            .rows_affected(),
        1
    );
}

#[tokio::test]
async fn an_expired_claim_cannot_create_a_hold() {
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory).await;
    let lease = unkeyed_lease(&store).await;
    expire(&store, lease.id).await;
    for kind in [super::exclusive::EXCLUSIVE, super::exclusive::SLOT] {
        assert!(!store.hold(kind, "missing", lease, LEASE).await.unwrap());
    }
}

#[tokio::test]
async fn a_delayed_claim_cannot_overwrite_its_successors_hold() {
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory).await;
    let old = unkeyed_lease(&store).await;
    expire(&store, old.id).await;
    let live = claim_one(&store).await;
    assert_eq!(old.id, live.id);
    assert_eq!(old.generation + 1, live.generation);
    for kind in [super::exclusive::EXCLUSIVE, super::exclusive::SLOT] {
        assert!(store.hold(kind, "held", live, LEASE).await.unwrap());
        let overwritten = store.hold(kind, "held", old, LEASE).await.unwrap();
        assert!(!store.release(old).await.unwrap());
        let query = Query::select()
            .column("state")
            .from(store.control_table())
            .cond_where(store.control_row(kind, "held"))
            .to_owned();
        let generation = store
            .database
            .query_one(&query)
            .await
            .unwrap()
            .map(|r| r.try_get::<i64>("", "state").unwrap());
        assert_eq!(
            (overwritten, generation),
            (false, Some(live.generation as i64))
        );
    }
    assert!(store.renew(live, LEASE).await.unwrap());
    assert!(store.release(live).await.unwrap());
}

#[tokio::test]
async fn only_the_live_owner_and_incarnation_can_reenter_a_hold() {
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory).await;
    let lease = unkeyed_lease(&store).await;
    for kind in [super::exclusive::EXCLUSIVE, super::exclusive::SLOT] {
        assert!(store.hold(kind, "reentry", lease, LEASE).await.unwrap());
        assert!(store.hold(kind, "reentry", lease, LEASE).await.unwrap());
        let mut wrong_owner = lease;
        wrong_owner.owner[0] ^= 1;
        let mut wrong_incarnation = lease;
        wrong_incarnation.incarnation[0] ^= 1;
        for invalid in [wrong_owner, wrong_incarnation] {
            assert!(!store.hold(kind, "reentry", invalid, LEASE).await.unwrap());
        }
    }
    assert!(store.release(lease).await.unwrap());
}
