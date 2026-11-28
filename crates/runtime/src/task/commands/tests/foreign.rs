//! `task list --foreign-format` 与 `task cancel --foreign-format` 经共享存储列出、取消读不懂信封格式的记录。

use super::super::task::{cancel_foreign, foreign_table};
use crate::task::storage::{
    SqlTaskStore, SqlTaskStoreConfig, StoredTaskType, TaskAdmission, TaskStore, ENVELOPE_FORMAT,
};
use crate::task::{TaskId, TaskPriority, TaskService, TaskSettings, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::Actor;

fn record(format: u8) -> TaskAdmission {
    let input = Bytes::from(vec![format, 1, 2]);
    TaskAdmission {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        task_type: StoredTaskType {
            kind: 44_501,
            name: "test.foreign.retired".into(),
            version: 1,
        },
        fingerprint: *blake3::hash(&input).as_bytes(),
        input,
        due_unix_ms: 0,
        scheduled: false,
        idempotency: None,
        actor: Actor::system(),
        priority: TaskPriority::Normal,
        trace: None,
        exclusive: None,
        unique: None,
    }
}

/// 当前版本可读的记录保持不动；未识别格式的记录支持批量列出与取消，取消后从列表中移除并在无剩余可取消项时终止。
#[tokio::test]
async fn foreign_format_records_are_listed_and_cancelled_in_bulk() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("tasks.sqlite");
    let config = SqlTaskStoreConfig {
        url: format!("sqlite://{}?mode=rwc", file.display()).into(),
        ..SqlTaskStoreConfig::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let (settings, state) = (TaskSettings::default(), Default::default());
    let service = TaskService::with_sql_storage(settings, state, store.clone())
        .await
        .unwrap();
    let readable = record(ENVELOPE_FORMAT);
    store.admit(readable.clone()).await.unwrap();
    for format in [ENVELOPE_FORMAT + 1, ENVELOPE_FORMAT + 2, 0] {
        store.admit(record(format)).await.unwrap();
    }
    assert_eq!(foreign_table(&service).await.unwrap().rows().len(), 3);
    assert_eq!(cancel_foreign(&service).await.unwrap(), 3);
    assert!(foreign_table(&service).await.unwrap().rows().is_empty());
    assert_eq!(cancel_foreign(&service).await.unwrap(), 0);
    let kept = store.get(readable.id).await.unwrap().unwrap();
    assert_eq!(kept.status, TaskStatus::Queued);
    service.shutdown().await.unwrap();
    store.close().await.unwrap();
}
