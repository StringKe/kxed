use super::Isolated;
use kxed_core::audit::{ActorIdKind, AUDIT_COLUMNS};
use kxed_runtime::task::storage::{SqlTaskStore, TaskStoreError};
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
async fn tables_missing_audit_columns_fail_closed_without_ddl() {
    let errors = Errors::default();
    let _subscriber = tracing::subscriber::set_default(errors.clone());
    kxed_core::testing::pin_callsite_interest();
    let isolated = Isolated::new().await;
    let database = &isolated.database;
    SqlTaskStore::migrate(database, ActorIdKind::BigInt)
        .await
        .unwrap();
    for table in AUDITED {
        for column in AUDIT_COLUMNS {
            database
                .execute_unprepared(&format!("ALTER TABLE {table} DROP COLUMN {column}"))
                .await
                .unwrap();
        }
    }

    errors.0.lock().unwrap().clear();
    let error = SqlTaskStore::migrate(database, ActorIdKind::BigInt).await;
    assert_eq!(error, Err(TaskStoreError::SchemaMismatch));
    let logged = std::mem::take(&mut *errors.0.lock().unwrap());
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert!(
        logged[0].contains("missing required audit column"),
        "{logged:?}"
    );
    let probe = "SELECT created_at FROM kxed_task_records";
    assert!(database.execute_unprepared(probe).await.is_err());
    isolated.close().await;
}

#[tokio::test]
async fn audit_columns_of_another_actor_id_kind_fail_closed_without_ddl() {
    let errors = Errors::default();
    let _subscriber = tracing::subscriber::set_default(errors.clone());
    kxed_core::testing::pin_callsite_interest();
    let isolated = Isolated::new().await;
    let database = &isolated.database;
    SqlTaskStore::migrate(database, ActorIdKind::BigInt)
        .await
        .unwrap();
    for kind in [ActorIdKind::Uuid, ActorIdKind::Varchar(64)] {
        errors.0.lock().unwrap().clear();
        assert_eq!(
            SqlTaskStore::migrate(database, kind).await,
            Err(TaskStoreError::SchemaMismatch),
            "{kind:?}"
        );
        let logged = std::mem::take(&mut *errors.0.lock().unwrap());
        assert_eq!(logged.len(), 1, "{logged:?}");
        assert!(
            logged[0].contains("does not match the configured actor id kind"),
            "{logged:?}"
        );
    }

    SqlTaskStore::migrate(database, ActorIdKind::BigInt)
        .await
        .unwrap();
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
        *metadata.level() == Level::ERROR && metadata.target().starts_with("kxed_runtime::task::")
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
