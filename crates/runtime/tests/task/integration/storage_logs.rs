use crate::support::logs::Logs;
use bytes::Bytes;
use kxed_core::audit::{Actor, ActorIdKind};
use kxed_runtime::task::storage::{
    SqlTaskStore, StoredTaskType, TaskAdmission, TaskStore, TaskStoreError,
};
use kxed_runtime::task::TaskId;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, Database};
use std::collections::BTreeMap;
use tracing::Level;

const STORAGE: &str = "kxed_runtime::task::storage";

fn admission() -> TaskAdmission {
    TaskAdmission {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        task_type: StoredTaskType {
            kind: 100,
            name: "storage_logs".into(),
            version: 1,
        },
        input: Bytes::from_static(b"payload"),
        due_unix_ms: 0,
        scheduled: false,
        idempotency: None,
        fingerprint: *blake3::hash(b"payload").as_bytes(),
        actor: Actor::system(),
        priority: kxed_runtime::task::TaskPriority::Normal,
        trace: None,
        exclusive: None,
        unique: None,
    }
}

/// 错误值只剩 `CorruptRecord` 与 `Unavailable`，要修的是哪条记录、后端报了哪类错误只能从日志得知；驱动原文不进日志。
#[tokio::test]
async fn corrupt_records_and_backend_failures_are_logged_with_their_cause() {
    let logs = Logs::new(STORAGE);
    let _scope = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let database = Database::connect(url.as_str()).await.unwrap();
    SqlTaskStore::migrate(&database, ActorIdKind::BigInt)
        .await
        .unwrap();
    let store = SqlTaskStore::new(database.clone(), "logs", ActorIdKind::BigInt)
        .await
        .unwrap();
    let id = store.admit(admission()).await.unwrap();
    let corrupt = Query::update()
        .table("kxed_task_records")
        .value("format_version", 999_i64)
        .and_where(Expr::col("namespace").eq("logs"))
        .to_owned();
    database.execute(&corrupt).await.unwrap();
    assert!(matches!(
        store.get(id).await,
        Err(TaskStoreError::CorruptRecord)
    ));
    let expected = BTreeMap::from([
        (
            "message".to_owned(),
            "stored Task record is corrupt or uses an unsupported format".to_owned(),
        ),
        ("task_id".to_owned(), id.to_string()),
    ]);
    assert_eq!(logs.take(), [(Level::ERROR, expected)]);

    kxed_runtime::task::storage::reset_warn_throttle();
    database
        .execute_unprepared("DROP TABLE kxed_task_records")
        .await
        .unwrap();
    assert!(matches!(
        store.get(id).await,
        Err(TaskStoreError::Unavailable)
    ));
    let [(level, fields)] = logs.take().try_into().unwrap();
    assert_eq!(level, Level::WARN);
    assert_eq!(
        fields["message"],
        "Task storage backend call failed; treated as transient Unavailable"
    );
    assert_eq!(fields["suppressed"], "0");
    assert_eq!(fields["kind"], "database");
    assert_eq!(fields["code"], "1", "{fields:?}");
    assert!(
        fields
            .values()
            .all(|value| !value.contains("no such table")),
        "{fields:?}"
    );
    assert!(matches!(
        store.get(id).await,
        Err(TaskStoreError::Unavailable)
    ));
    assert!(
        logs.take().is_empty(),
        "a second failure inside the interval is not logged at warn"
    );

    assert!(matches!(
        SqlTaskStore::migrate(&database, ActorIdKind::Uuid).await,
        Err(TaskStoreError::SchemaMismatch)
    ));
    let expected = BTreeMap::from([
        (
            "message".to_owned(),
            "task storage audit column type does not match the configured actor id kind".to_owned(),
        ),
        ("table".to_owned(), "kxed_cron_schedules".to_owned()),
        ("column".to_owned(), "created_by_id".to_owned()),
        ("actual".to_owned(), "INTEGER".to_owned()),
        ("expected".to_owned(), "blob".to_owned()),
    ]);
    assert_eq!(logs.take(), [(Level::ERROR, expected)]);
}

/// 密码里未编码的 `#` 让连接串无法按 URL 解析；驱动的解析错误原样带出整条连接串，不能进入日志。
#[cfg(feature = "task-postgres")]
#[tokio::test]
async fn an_unparsable_connection_url_is_rejected_without_logging_credentials() {
    use kxed_runtime::task::storage::SqlTaskStoreConfig;

    let logs = Logs::new(STORAGE);
    let _scope = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let config =
        SqlTaskStoreConfig::default().with_url("postgres://app:p#ss/sentinel-password@db:5432/app");
    let error = SqlTaskStore::connect(&config).await.err();
    let logged = logs.take();
    assert!(
        logged.iter().all(|(_, fields)| fields
            .values()
            .all(|value| !value.contains("sentinel-password"))),
        "{logged:?}"
    );
    let rejected = TaskStoreError::InvalidConfig("url is not a parseable connection URL");
    assert_eq!(error, Some(rejected));
    assert_eq!(config.validate(), Err(rejected));
}
