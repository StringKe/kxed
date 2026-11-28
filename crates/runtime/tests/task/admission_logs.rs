#![cfg(feature = "task-sqlite")]

use bytes::Bytes;
use kxed_core::audit::{Actor, ActorIdKind};
use kxed_runtime::task::storage::{
    SqlTaskStore, StoredTaskType, TaskAdmission, TaskStore, TaskStoreError,
};
use kxed_runtime::task::TaskId;
use sea_orm::{ConnectionTrait, Database};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

type Entry = (Level, BTreeMap<String, String>);

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<Entry>>>);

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
        *metadata.level() <= Level::WARN && metadata.target().starts_with("kxed_runtime::task::")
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
            name: "admission_logs".into(),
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

/// 接纳的 INSERT 在磁盘错误（ENOSPC、EIO）下失败时，调用方只拿到错误值，原因只能从日志里的 kind 与 code 得知；驱动原文不进日志。
#[tokio::test]
async fn a_failed_admission_write_logs_the_error_cause() {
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
    let store = SqlTaskStore::new(database.clone(), "admission", ActorIdKind::BigInt)
        .await
        .unwrap();
    database
        .execute_unprepared(
            "CREATE TRIGGER refuse_inserts BEFORE INSERT ON kxed_task_records \
             BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END",
        )
        .await
        .unwrap();

    // group commit 把失败的批次整体回滚，调用方得到确定的 Unavailable。
    assert_eq!(
        store.admit(admission()).await,
        Err(TaskStoreError::Unavailable)
    );
    let entries = std::mem::take(&mut *logs.0.lock().unwrap());
    let [(level, fields)] = entries.try_into().unwrap();
    assert_eq!(level, Level::WARN);
    assert_eq!(
        fields["message"],
        "Task storage backend call failed; the write was not confirmed"
    );
    assert_eq!(fields["suppressed"], "0");
    assert_eq!(fields["kind"], "database");
    assert_eq!(fields["code"], "1811", "{fields:?}");
    assert!(
        fields.values().all(|value| !value.contains("disk is full")),
        "{fields:?}"
    );
}
