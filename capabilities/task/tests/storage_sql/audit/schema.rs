use super::cron::schedule;
use super::{audit_row, by, user, Isolated, RECORDS};
use crate::support::admission;
use kxed_core::audit::{Actor, ActorIdKind, AUDIT_COLUMNS};
use kxed_task::storage::{CronStore, SqlTaskStore, TaskStore, TaskStoreError};
use sea_orm::ConnectionTrait;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

const AUDITED: [&str; 5] = [
    "kxed_task_records",
    "kxed_cron_schedules",
    "kxed_cron_occurrences",
    "kxed_task_graphs",
    "kxed_task_graph_children",
];

#[tokio::test]
async fn legacy_tables_gain_audit_columns_and_existing_rows_read_back_as_system() {
    let isolated = Isolated::new().await;
    let database = &isolated.database;
    SqlTaskStore::migrate(database, ActorIdKind::BigInt)
        .await
        .unwrap();
    let store = SqlTaskStore::new(database.clone(), "legacy", ActorIdKind::BigInt)
        .await
        .unwrap();
    let mut task = admission();
    task.actor = user("42");
    store.admit(task.clone()).await.unwrap();
    let cron = schedule(user("5"));
    store.register_cron(cron.clone()).await.unwrap();
    for table in AUDITED {
        for column in AUDIT_COLUMNS {
            database
                .execute_unprepared(&format!("ALTER TABLE {table} DROP COLUMN {column}"))
                .await
                .unwrap();
        }
    }

    SqlTaskStore::migrate(database, ActorIdKind::BigInt)
        .await
        .unwrap();
    let backfilled = audit_row(database, "legacy", RECORDS, "id", task.id.to_string()).await;
    assert_eq!(backfilled.created_by, by(0, ""));
    assert_eq!(backfilled.updated_by, by(0, ""));
    assert!(!backfilled.created_at.is_empty());
    assert_eq!(backfilled.created_at, backfilled.updated_at);
    assert_eq!(backfilled.deleted_at, None);
    assert_eq!(backfilled.deleted_by, (None, None));
    let stored = store.get(task.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, Actor::system());
    let stored = store.get_cron(cron.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, Actor::system());

    let mut fresh = admission();
    fresh.actor = user("43");
    store.admit(fresh.clone()).await.unwrap();
    let stored = store.get(fresh.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, user("43"));
    SqlTaskStore::migrate(database, ActorIdKind::BigInt)
        .await
        .unwrap();
    isolated.close().await;
}

#[tokio::test]
async fn audit_columns_of_another_actor_id_kind_fail_closed_without_ddl() {
    let isolated = Isolated::new().await;
    let database = &isolated.database;
    SqlTaskStore::migrate(database, ActorIdKind::BigInt)
        .await
        .unwrap();
    database
        .execute_unprepared("ALTER TABLE kxed_task_graph_children DROP COLUMN deleted_by_type")
        .await
        .unwrap();
    for kind in [ActorIdKind::Uuid, ActorIdKind::Varchar(64)] {
        assert_eq!(
            SqlTaskStore::migrate(database, kind).await,
            Err(TaskStoreError::SchemaMismatch),
            "{kind:?}"
        );
    }
    let probe = "SELECT deleted_by_type FROM kxed_task_graph_children";
    assert!(database.execute_unprepared(probe).await.is_err());

    SqlTaskStore::migrate(database, ActorIdKind::BigInt)
        .await
        .unwrap();
    database.execute_unprepared(probe).await.unwrap();
    isolated.close().await;
}

/// 本线程上 Task 存储写出的 error 日志正文。
#[derive(Clone, Default)]
struct Errors(Arc<Mutex<Vec<String>>>);

struct Message(String);

impl Visit for Message {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

impl Subscriber for Errors {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() == Level::ERROR && metadata.target().starts_with("kxed_task::")
    }

    fn event(&self, event: &Event<'_>) {
        let mut message = Message(String::new());
        event.record(&mut message);
        self.0.lock().unwrap().push(message.0);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// 改名前的列还在表上：启动拒绝并点名表与旧列，不补现名列，旧列与新列不会并存；按升级指南改名后照常启动。
#[tokio::test]
async fn a_table_with_a_column_from_before_its_rename_fails_closed_without_adding_the_new_one() {
    let errors = Errors::default();
    let _subscriber = tracing::subscriber::set_default(errors.clone());
    kxed_core::testing::pin_callsite_interest();
    let isolated = Isolated::new().await;
    let database = &isolated.database;
    SqlTaskStore::migrate(database, ActorIdKind::BigInt)
        .await
        .unwrap();
    let rename = async |table: &str, from: &str, to: &str| {
        let statement = format!("ALTER TABLE {table} RENAME COLUMN {from} TO {to}");
        database.execute_unprepared(&statement).await.unwrap();
    };
    for (table, current, old) in [
        (RECORDS, "due_unix_ms", "due_unix_millis"),
        (RECORDS, "dead_unix_ms", "dead_unix_millis"),
        ("kxed_task_control", "until_unix_ms", "until_unix_millis"),
    ] {
        rename(table, current, old).await;
        errors.0.lock().unwrap().clear();
        let error = SqlTaskStore::migrate(database, ActorIdKind::BigInt).await;
        assert_eq!(error, Err(TaskStoreError::SchemaMismatch), "{table}.{old}");
        assert_eq!(
            error.unwrap_err().to_string(),
            "task storage schema does not match this version: the error log names the table and column"
        );
        let logged = std::mem::take(&mut *errors.0.lock().unwrap());
        assert_eq!(logged.len(), 1, "{logged:?}");
        assert!(
            logged[0].contains(&format!("{table} still has the column {old}")),
            "{logged:?}"
        );
        let probe = format!("SELECT {current} FROM {table}");
        assert!(
            database.execute_unprepared(&probe).await.is_err(),
            "{probe}"
        );
        rename(table, old, current).await;
        SqlTaskStore::migrate(database, ActorIdKind::BigInt)
            .await
            .unwrap();
    }
    isolated.close().await;
}

/// 控制表的旧列在补其余表的后加列之前拦下：MySQL 与 TiDB 的 ALTER 隐式提交，先补列再拒绝就收不回。
#[tokio::test]
async fn a_renamed_control_column_fails_closed_before_records_gain_a_missing_column() {
    let errors = Errors::default();
    let _subscriber = tracing::subscriber::set_default(errors.clone());
    kxed_core::testing::pin_callsite_interest();
    let isolated = Isolated::new().await;
    let database = &isolated.database;
    SqlTaskStore::migrate(database, ActorIdKind::BigInt)
        .await
        .unwrap();
    for statement in [
        format!("ALTER TABLE {RECORDS} DROP COLUMN unexplained"),
        "ALTER TABLE kxed_task_control RENAME COLUMN until_unix_ms TO until_unix_millis".to_owned(),
    ] {
        database.execute_unprepared(&statement).await.unwrap();
    }
    errors.0.lock().unwrap().clear();

    let error = SqlTaskStore::migrate(database, ActorIdKind::BigInt).await;
    assert_eq!(error, Err(TaskStoreError::SchemaMismatch));
    let logged = std::mem::take(&mut *errors.0.lock().unwrap());
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert!(
        logged[0].contains("kxed_task_control still has the column until_unix_millis"),
        "{logged:?}"
    );
    let probe = format!("SELECT unexplained FROM {RECORDS}");
    assert!(
        database.execute_unprepared(&probe).await.is_err(),
        "{probe}"
    );

    let restore = "ALTER TABLE kxed_task_control RENAME COLUMN until_unix_millis TO until_unix_ms";
    database.execute_unprepared(restore).await.unwrap();
    SqlTaskStore::migrate(database, ActorIdKind::BigInt)
        .await
        .unwrap();
    database.execute_unprepared(&probe).await.unwrap();
    isolated.close().await;
}
