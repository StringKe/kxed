#![cfg(feature = "storage-sqlite")]

use bytes::Bytes;
use kxed_core::audit::{Actor, ActorIdKind};
use kxed_task::storage::{SqlTaskStore, StoredTaskType, TaskAdmission, TaskStore, TaskStoreError};
use kxed_task::TaskId;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, Database};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

type Entry = (Level, BTreeMap<String, String>);

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<Entry>>>);

impl Logs {
    fn take(&self) -> Vec<Entry> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

#[derive(Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl Subscriber for Logs {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() <= Level::WARN && metadata.target().starts_with("kxed_task::")
    }

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        self.0
            .lock()
            .unwrap()
            .push((*event.metadata().level(), fields.0));
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn admission() -> TaskAdmission {
    TaskAdmission {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        task_type: StoredTaskType {
            kind: 100,
            identity: "storage_logs".into(),
            version: 1,
        },
        input: Bytes::from_static(b"payload"),
        due_unix_millis: 0,
        scheduled: false,
        idempotency: None,
        fingerprint: *blake3::hash(b"payload").as_bytes(),
        actor: Actor::system(),
    }
}

/// 错误值只剩 `CorruptRecord` 与 `Unavailable`，要修的是哪条记录、后端到底报了什么只能从日志得知。
#[tokio::test]
async fn corrupt_records_and_backend_failures_are_logged_with_their_cause() {
    let logs = Logs::default();
    tracing::subscriber::set_global_default(logs.clone()).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let database = Database::connect(url.as_str()).await.unwrap();
    SqlTaskStore::migrate(&database, ActorIdKind::BigInt)
        .await
        .unwrap();
    let store = SqlTaskStore::new(database.clone(), "logs", ActorIdKind::BigInt).unwrap();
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
    assert!(
        fields["error"].contains("no such table: kxed_task_records"),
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
#[cfg(feature = "storage-postgres")]
#[tokio::test]
async fn an_unparsable_connection_url_is_rejected_without_logging_credentials() {
    use kxed_task::storage::SqlTaskStoreConfig;

    let logs = Logs::default();
    let _scope = tracing::subscriber::set_default(logs.clone());
    let config = SqlTaskStoreConfig {
        url: "postgres://app:p#ss/sentinel-password@db:5432/app"
            .to_owned()
            .into(),
        ..Default::default()
    };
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
