use super::CONTROL;
use crate::storage::sql::SqlTaskStore;
use crate::storage::{
    Exclusive, ExclusivePolicy, StoredTaskType, TaskAdmission, TaskClaim, TaskStore,
};
use crate::TaskId;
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
        due_unix_millis: 0,
        scheduled: false,
        idempotency: None,
        fingerprint: *blake3::hash(b"input").as_bytes(),
        actor: Actor::system(),
        priority: crate::TaskPriority::Normal,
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

/// 续占用失败过一次、占用先于租约到期并被同键记录取走后，持有者的续租返回 false：
/// worker 据此撤销执行，同一个键上不会有两条记录同时在跑。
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
        .table(CONTROL)
        .value("payload", TaskId::from_bytes([7; 16]).to_string())
        .and_where(Expr::col("name").eq("account:9"))
        .to_owned();
    store.database.execute(&taken).await.unwrap();
    assert!(!store.renew(lease, LEASE).await.unwrap());
}
