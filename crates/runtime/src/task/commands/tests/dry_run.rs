//! `task cancel` / `task dead retry|purge` / `cron run` 的 `--dry-run` 零副作用单测。

use super::super::cron::{cron_run_preview, preview_cron_run};
use super::super::dead::{preview_purge, preview_retry};
use super::super::task::{count_pending_matches, preview_cancel};
use super::{CHARGE, REPORT};
use crate::task::storage::{
    SqlTaskStore, SqlTaskStoreConfig, StoredTaskType, TaskAdmission, TaskStore,
};
use crate::task::{
    CronSchedule, CronScheduleId, CronScheduleInfo, CronScheduleRow, DeadLetterQuery, NormalTask,
    RetryPolicy, TaskBacklog, TaskCtx, TaskId, TaskMode, TaskPriority, TaskService, TaskSettings,
    TaskSpec, TaskStatus,
};
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_core::command::Output;
use kxed_core::testing::UNTESTED_LEASE;
use serde_json::json;
use std::collections::BTreeMap;
use std::time::SystemTime;

fn assert_dry_run_note(output: &Output) {
    let notes = match output.body() {
        Output::Record(record) => record.notes(),
        other => panic!("expected record, got {other:?}"),
    };
    assert!(
        notes.iter().any(|note| note.starts_with("dry-run:")),
        "missing dry-run note in {notes:?}"
    );
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct DryRunJob;

impl TaskSpec for DryRunJob {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_591;
    const NAME: &'static str = "test.dry_run.job";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const DEAD_LETTER: bool = true;
    const RETRY: RetryPolicy = RetryPolicy::none();
}

impl NormalTask for DryRunJob {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        Err("boom".to_owned())
    }
}

async fn sqlite_service() -> (tempfile::TempDir, SqlTaskStore, TaskService) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("dry_run_tasks.sqlite");
    let config = SqlTaskStoreConfig {
        url: format!("sqlite://{}?mode=rwc", file.display()).into(),
        ..SqlTaskStoreConfig::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let service =
        TaskService::with_sql_storage(TaskSettings::default(), Default::default(), store.clone())
            .await
            .unwrap();
    (dir, store, service)
}

#[tokio::test]
async fn task_cancel_dry_run_previews_by_id_all_and_foreign_without_mutating_storage() {
    let (_dir, store, service) = sqlite_service().await;
    service.register_normal::<DryRunJob>().unwrap();
    let handle = service
        .submit(DryRunJob)
        .after(UNTESTED_LEASE)
        .await
        .unwrap();

    let by_id = preview_cancel(&service, Some(handle.id()), false, None, None, false)
        .await
        .unwrap();
    assert_eq!(by_id.to_json()["dry_run"], json!(true));
    assert_eq!(by_id.to_json()["would_cancel"], json!(true));
    assert_dry_run_note(&by_id);
    assert_eq!(handle.status().await.unwrap(), TaskStatus::Scheduled);

    let all = preview_cancel(&service, None, true, None, None, false)
        .await
        .unwrap();
    assert_eq!(all.to_json()["dry_run"], json!(true));
    assert_eq!(all.to_json()["would_cancel"], json!(1));
    assert_eq!(all.to_json()["more"], json!(false));
    assert_eq!(handle.status().await.unwrap(), TaskStatus::Scheduled);

    let foreign = preview_cancel(&service, None, false, None, None, true)
        .await
        .unwrap();
    assert_eq!(foreign.to_json()["dry_run"], json!(true));
    assert_eq!(foreign.to_json()["would_cancel"], json!(0));

    // Verify count_pending_matches filters by alias and queue accurately.
    let rows = vec![
        TaskBacklog {
            name: "ChargeCard".to_owned(),
            scheduled: 2,
            queued: 1,
            running: 5,
            ..TaskBacklog::default()
        },
        TaskBacklog {
            name: "Report".to_owned(),
            scheduled: 4,
            queued: 0,
            ..TaskBacklog::default()
        },
    ];
    let declared = [&CHARGE, &REPORT];
    let routes = BTreeMap::new();
    assert_eq!(
        count_pending_matches(&declared, &routes, &rows, Some("Charge"), Some("billing")),
        3
    );
    assert_eq!(
        count_pending_matches(&declared, &routes, &rows, Some("Report"), Some("billing")),
        0
    );
    drop(store);
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn task_dead_retry_and_purge_dry_run_count_dead_letters_without_mutating() {
    let (_dir, store, service) = sqlite_service().await;
    service.register_normal::<DryRunJob>().unwrap();
    let handle = service.submit(DryRunJob).await.unwrap();
    let _ = handle.outcome().await;
    assert_eq!(handle.status().await.unwrap(), TaskStatus::Dead);

    let retry_all = preview_retry(&service, &[], true, None, None)
        .await
        .unwrap();
    assert_eq!(retry_all.to_json()["dry_run"], json!(true));
    assert_eq!(retry_all.to_json()["would_retry"], json!(1));
    assert_dry_run_note(&retry_all);

    let missing_id = TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes());
    let retry_ids = preview_retry(&service, &[handle.id(), missing_id], false, None, None)
        .await
        .unwrap();
    assert_eq!(retry_ids.to_json()["would_retry"], json!(1));

    let purge_all = preview_purge(&service, &[], true, None).await.unwrap();
    assert_eq!(purge_all.to_json()["dry_run"], json!(true));
    assert_eq!(purge_all.to_json()["would_purge"], json!(1));
    assert_eq!(purge_all.to_json()["more"], json!(false));
    assert_dry_run_note(&purge_all);

    let purge_ids = preview_purge(&service, &[handle.id(), missing_id], false, None)
        .await
        .unwrap();
    assert_eq!(purge_ids.to_json()["would_purge"], json!(1));

    // Dead letter is still intact in storage.
    let remaining = service
        .dead_letters(DeadLetterQuery {
            name: None,
            after: None,
            limit: 16,
        })
        .await
        .unwrap();
    assert_eq!(remaining.letters.len(), 1);
    assert_eq!(remaining.letters[0].id, handle.id());

    // Also ensure pending admission isn't counted as dead.
    let far = store.clock().await.unwrap() + 86_400_000;
    let pending_id = TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes());
    let input = Bytes::from_static(b"{}");
    store
        .admit(TaskAdmission {
            id: pending_id,
            task_type: StoredTaskType {
                kind: DryRunJob::KEY,
                name: DryRunJob::NAME.into(),
                version: 1,
            },
            fingerprint: *blake3::hash(&input).as_bytes(),
            input,
            due_unix_ms: far,
            scheduled: true,
            idempotency: None,
            actor: Actor::system(),
            priority: TaskPriority::Normal,
            trace: None,
            exclusive: None,
            unique: None,
        })
        .await
        .unwrap();
    let retry_non_dead = preview_retry(&service, &[pending_id], false, None, None)
        .await
        .unwrap();
    assert_eq!(retry_non_dead.to_json()["would_retry"], json!(0));

    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn cron_run_dry_run_previews_schedule_without_enqueuing_tasks() {
    let (_dir, _store, service) = sqlite_service().await;
    service.register_normal::<DryRunJob>().unwrap();
    let schedule = service
        .schedule_cron::<DryRunJob>(CronSchedule::parse("0 * * * *").unwrap(), DryRunJob)
        .await
        .unwrap();

    let by_id = preview_cron_run(&service, &schedule.id().to_string())
        .await
        .unwrap();
    assert_eq!(by_id.to_json()["dry_run"], json!(true));
    assert_eq!(by_id.to_json()["would_run"], json!(true));
    assert_eq!(by_id.to_json()["task"], json!(DryRunJob::NAME));
    assert_dry_run_note(&by_id);
    assert!(service.backlog().await.unwrap().is_empty());

    let missing = preview_cron_run(&service, &CronScheduleId::from_bytes([7; 16]).to_string())
        .await
        .unwrap_err();
    assert_eq!(missing.code(), Some("task_not_found"));

    let row = CronScheduleRow {
        task: DryRunJob::NAME.to_owned(),
        declared: true,
        info: CronScheduleInfo {
            id: schedule.id(),
            name: Some("hourly".to_owned()),
            label: None,
            description: None,
            expression: "0 * * * *".to_owned(),
            next_due: Some(SystemTime::UNIX_EPOCH),
            paused: false,
        },
    };
    let preview = cron_run_preview(row);
    assert_eq!(preview.to_json()["would_run"], json!(true));

    service.shutdown().await.unwrap();
}
