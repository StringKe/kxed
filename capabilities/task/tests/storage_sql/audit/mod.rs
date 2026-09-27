use super::support::{admission, claim, connect, DatabaseFixture, DATABASE_SLOTS};
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_task::storage::{TaskCheckpoint, TaskClaim, TaskStore, TaskStoreError};
use kxed_task::TaskStatus;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend};
use std::time::Duration;

mod cron;
mod graph;
mod kinds;
mod schema;

const RECORDS: &str = "kxed_task_records";

fn user(id: &str) -> Actor {
    Actor::new("user", id).unwrap()
}

fn admin() -> Actor {
    Actor::new("admin", "9").unwrap()
}

fn by(id: i64, actor_type: &str) -> (i64, String) {
    (id, actor_type.to_owned())
}

/// 审计用例不以租约到期为前提；共享测试库的并行负载能让 5 秒测试租期在用例中途到期，受租约保护的写入随之按合同落空。
fn held(owner: u8) -> TaskClaim {
    TaskClaim {
        lease_for: Duration::from_secs(300),
        ..claim(owner)
    }
}

/// BigInt 审计列的一行；时刻统一转成文本，只比较是否变化。
#[derive(Debug, PartialEq)]
struct AuditRow {
    created_at: String,
    created_by: (i64, String),
    updated_at: String,
    updated_by: (i64, String),
    deleted_at: Option<String>,
    deleted_by: (Option<i64>, Option<String>),
}

async fn audit_row(
    database: &DatabaseConnection,
    table: &'static str,
    key: &'static str,
    value: String,
) -> AuditRow {
    let text = |column: &str| match database.get_database_backend() {
        DbBackend::MySql => Expr::cust(format!("CAST({column} AS CHAR)")),
        _ => Expr::cust(format!("CAST({column} AS TEXT)")),
    };
    let query = Query::select()
        .expr_as(text("created_at"), "created_at")
        .expr_as(text("updated_at"), "updated_at")
        .expr_as(text("deleted_at"), "deleted_at")
        .columns([
            "created_by_id",
            "created_by_type",
            "updated_by_id",
            "updated_by_type",
            "deleted_by_id",
            "deleted_by_type",
        ])
        .from(table)
        .and_where(Expr::col(key).eq(value))
        .to_owned();
    let row = database.query_one(&query).await.unwrap().unwrap();
    AuditRow {
        created_at: row.try_get("", "created_at").unwrap(),
        created_by: (
            row.try_get("", "created_by_id").unwrap(),
            row.try_get("", "created_by_type").unwrap(),
        ),
        updated_at: row.try_get("", "updated_at").unwrap(),
        updated_by: (
            row.try_get("", "updated_by_id").unwrap(),
            row.try_get("", "updated_by_type").unwrap(),
        ),
        deleted_at: row.try_get("", "deleted_at").unwrap(),
        deleted_by: (
            row.try_get("", "deleted_by_id").unwrap(),
            row.try_get("", "deleted_by_type").unwrap(),
        ),
    }
}

/// 把 updated_by_* 改成探针值，之后的写入是否改写更新者由它判定。
async fn probe(fixture: &DatabaseFixture, table: &'static str, key: &'static str, value: String) {
    // 带上主键前缀 namespace，MySQL 才只锁目标行；否则全表加锁会让并发用例的 SKIP LOCKED 领取落空。
    let statement = Query::update()
        .table(table)
        .value("updated_by_id", 7_i64)
        .value("updated_by_type", "probe")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col(key).eq(value))
        .to_owned();
    assert_eq!(
        fixture
            .database
            .execute(&statement)
            .await
            .unwrap()
            .rows_affected(),
        1
    );
}

/// 改动表结构的用例使用独立的库或 schema，不影响共享测试库上的并发用例。
struct Isolated {
    database: DatabaseConnection,
    cleanup: Option<(DatabaseConnection, String)>,
    _directory: tempfile::TempDir,
    _slot: tokio::sync::SemaphorePermit<'static>,
}

impl Isolated {
    async fn new() -> Self {
        let slot = DATABASE_SLOTS.acquire().await.unwrap();
        let directory = tempfile::tempdir().unwrap();
        let sqlite = format!(
            "sqlite://{}?mode=rwc",
            directory.path().join("audit.sqlite").display()
        );
        let url = std::env::var("KXED_TEST_TASK_DATABASE_URL").unwrap_or_else(|_| sqlite.clone());
        let admin = connect(&url).await;
        let name = format!("kxed_audit_{}", uuid::Uuid::new_v4().simple());
        let (database, cleanup) = match admin.get_database_backend() {
            DbBackend::Postgres => {
                admin
                    .execute_unprepared(&format!("CREATE SCHEMA {name}"))
                    .await
                    .unwrap();
                let mut options = ConnectOptions::new(url);
                options
                    .max_connections(4)
                    .sqlx_logging(false)
                    .set_schema_search_path(name.clone());
                let database = Database::connect(options).await.unwrap();
                (database, format!("DROP SCHEMA {name} CASCADE"))
            }
            DbBackend::MySql => {
                admin
                    .execute_unprepared(&format!("CREATE DATABASE {name}"))
                    .await
                    .unwrap();
                let database = connect(&with_database(&url, &name)).await;
                (database, format!("DROP DATABASE {name}"))
            }
            _ => {
                admin.close().await.unwrap();
                return Self {
                    database: connect(&sqlite).await,
                    cleanup: None,
                    _directory: directory,
                    _slot: slot,
                };
            }
        };
        Self {
            database,
            cleanup: Some((admin, cleanup)),
            _directory: directory,
            _slot: slot,
        }
    }

    async fn close(self) {
        self.database.close().await.unwrap();
        if let Some((admin, statement)) = self.cleanup {
            admin.execute_unprepared(&statement).await.unwrap();
            admin.close().await.unwrap();
        }
    }
}

fn with_database(url: &str, name: &str) -> String {
    let (base, query) = match url.split_once('?') {
        Some((base, query)) => (base, format!("?{query}")),
        None => (url, String::new()),
    };
    let authority = base.find("://").map_or(0, |index| index + 3);
    let path = base[authority..]
        .find('/')
        .map_or(base.len(), |index| authority + index);
    format!("{}/{name}{query}", &base[..path])
}

#[tokio::test]
async fn admission_records_the_submitter_and_reads_it_back() {
    let fixture = DatabaseFixture::new().await;
    let mut task = admission();
    task.actor = user("42");
    fixture.store.admit(task.clone()).await.unwrap();
    let written = audit_row(&fixture.database, RECORDS, "id", task.id.to_string()).await;
    assert_eq!(written.created_by, by(42, "user"));
    assert_eq!(written.updated_by, by(42, "user"));
    assert_eq!(written.created_at, written.updated_at);
    assert_eq!(written.deleted_at, None);
    assert_eq!(written.deleted_by, (None, None));
    let stored = fixture.store.get(task.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, user("42"));

    let mut guest = admission();
    guest.actor = Actor::anonymous("guest").unwrap();
    fixture.store.admit(guest.clone()).await.unwrap();
    let written = audit_row(&fixture.database, RECORDS, "id", guest.id.to_string()).await;
    assert_eq!(written.created_by, by(0, "guest"));
    let stored = fixture.store.get(guest.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, guest.actor);
}

#[tokio::test]
async fn leasing_records_the_scheduler_and_renewal_leaves_audit_columns_untouched() {
    let fixture = DatabaseFixture::new().await;
    let mut task = admission();
    task.actor = user("42");
    fixture.store.admit(task.clone()).await.unwrap();
    let claimed = fixture.store.claim(held(1)).await.unwrap().pop().unwrap();
    assert_eq!(claimed.admission.actor, user("42"));
    let lease = claimed.lease.unwrap();
    let key = task.id.to_string();
    let written = audit_row(&fixture.database, RECORDS, "id", key.clone()).await;
    assert_eq!(written.created_by, by(42, "user"));
    assert_eq!(written.updated_by, by(0, "scheduler"));

    probe(&fixture, RECORDS, "id", key.clone()).await;
    let probed = audit_row(&fixture.database, RECORDS, "id", key.clone()).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(fixture
        .store
        .renew(lease, Duration::from_secs(30))
        .await
        .unwrap());
    assert_eq!(
        audit_row(&fixture.database, RECORDS, "id", key.clone()).await,
        probed
    );

    assert!(fixture.store.release(lease).await.unwrap());
    let released = audit_row(&fixture.database, RECORDS, "id", key).await;
    assert_eq!(released.updated_by, by(0, "scheduler"));
    assert_ne!(released.updated_at, probed.updated_at);
    assert_eq!(released.created_by, by(42, "user"));
}

#[tokio::test]
async fn checkpoint_and_settlement_record_the_submitter_as_updater() {
    let fixture = DatabaseFixture::new().await;
    let mut task = admission();
    task.actor = user("42");
    fixture.store.admit(task.clone()).await.unwrap();
    let lease = fixture.store.claim(held(1)).await.unwrap()[0]
        .lease
        .unwrap();
    let key = task.id.to_string();
    let progress = TaskCheckpoint {
        input: Bytes::from_static(b"attempt=1"),
        due_unix_millis: 0,
        status: TaskStatus::Running,
    };
    assert!(fixture.store.checkpoint(lease, progress).await.unwrap());
    let written = audit_row(&fixture.database, RECORDS, "id", key.clone()).await;
    assert_eq!(written.updated_by, by(42, "user"));

    probe(&fixture, RECORDS, "id", key.clone()).await;
    assert!(fixture
        .store
        .finish(
            lease,
            TaskStatus::Succeeded,
            "done".into(),
            Duration::from_secs(60)
        )
        .await
        .unwrap());
    let finished = audit_row(&fixture.database, RECORDS, "id", key).await;
    assert_eq!(finished.updated_by, by(42, "user"));
    assert_eq!(finished.created_by, by(42, "user"));
    assert_eq!(finished.deleted_at, None);
}

#[tokio::test]
async fn cancellation_records_the_caller_without_soft_deleting_the_task() {
    let fixture = DatabaseFixture::new().await;
    let mut task = admission();
    task.actor = user("42");
    fixture.store.admit(task.clone()).await.unwrap();
    assert_eq!(
        fixture
            .store
            .cancel(
                task.id,
                "cancelled".into(),
                Duration::from_secs(60),
                admin()
            )
            .await
            .unwrap(),
        Some(TaskStatus::Cancelled)
    );
    let written = audit_row(&fixture.database, RECORDS, "id", task.id.to_string()).await;
    assert_eq!(written.updated_by, by(9, "admin"));
    assert_eq!(written.created_by, by(42, "user"));
    assert_eq!(written.deleted_at, None);
    assert_eq!(written.deleted_by, (None, None));
    let stored = fixture.store.get(task.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, user("42"));
}

#[tokio::test]
async fn subjects_that_do_not_fit_the_actor_id_kind_are_rejected_before_writing() {
    let fixture = DatabaseFixture::new().await;
    let mut task = admission();
    task.actor = user("alice");
    assert_eq!(
        fixture.store.admit(task.clone()).await,
        Err(TaskStoreError::InvalidRecord)
    );
    assert!(fixture.store.get(task.id).await.unwrap().is_none());

    task.actor = user("42");
    fixture.store.admit(task.clone()).await.unwrap();
    assert_eq!(
        fixture
            .store
            .cancel(
                task.id,
                "cancelled".into(),
                Duration::from_secs(60),
                user("alice")
            )
            .await,
        Err(TaskStoreError::InvalidRecord)
    );
    let stored = fixture.store.get(task.id).await.unwrap().unwrap();
    assert_eq!(stored.status, TaskStatus::Queued);
    let written = audit_row(&fixture.database, RECORDS, "id", task.id.to_string()).await;
    assert_eq!(written.updated_by, by(42, "user"));
}
