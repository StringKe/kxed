//! `task cancel --all` 的名字与队列解析：别名取整个声明，未声明名按存储里的名字匹配，名字与队列同给取交集。

use super::super::task::{pending_name_known, pending_outcome};
use crate::task::storage::{
    SqlTaskStore, SqlTaskStoreConfig, StoredTaskType, TaskAdmission, TaskStore,
};
use crate::task::{
    NormalTask, PendingCancelReport, TaskControlError, TaskCtx, TaskId, TaskMode, TaskPriority,
    TaskService, TaskSettings, TaskSpec, TaskStatus,
};
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_core::command::{Output, USAGE_CODE};
use kxed_core::testing::UNTESTED_LEASE;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Charge;

impl TaskSpec for Charge {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_511;
    const NAME: &'static str = "test.pending.charge";
    const ALIASES: &'static [&'static str] = &["test.pending.charge-card"];
    const MODE: TaskMode = TaskMode::Normal;
    const QUEUE: &'static str = "billing";
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for Charge {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Report;

impl TaskSpec for Report {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_512;
    const NAME: &'static str = "test.pending.report";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for Report {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

/// 直接写进存储的记录；`scheduled` 的排到很久以后，Queued 的名字没有声明，都不会被本进程领取。
fn stored(name: &'static str, scheduled: bool, due_unix_ms: i64) -> TaskAdmission {
    let input = Bytes::from_static(b"pending");
    TaskAdmission {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        task_type: StoredTaskType {
            kind: crate::task::key_of(name),
            name: name.into(),
            version: 1,
        },
        fingerprint: *blake3::hash(&input).as_bytes(),
        input,
        due_unix_ms,
        scheduled,
        idempotency: None,
        actor: Actor::system(),
        priority: TaskPriority::Normal,
        trace: None,
        exclusive: None,
        unique: None,
    }
}

fn report(cancelled: u64, more: bool) -> PendingCancelReport {
    PendingCancelReport { cancelled, more }
}

#[tokio::test]
async fn cancel_pending_resolves_aliases_undeclared_names_and_queues() {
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
    service.register_normal::<Charge>().unwrap();
    service.register_normal::<Report>().unwrap();
    let later = || service.submit(Charge).after(UNTESTED_LEASE);
    let charges = [later().await.unwrap(), later().await.unwrap()];
    let report_task = service.submit(Report).after(UNTESTED_LEASE).await.unwrap();
    let far = store.clock().await.unwrap() + 86_400_000;
    store
        .admit(stored("test.pending.charge-card", true, far))
        .await
        .unwrap();
    for _ in 0..3 {
        store
            .admit(stored("test.pending.retired", false, 0))
            .await
            .unwrap();
    }

    let by_alias = service.cancel_pending(Some("test.pending.charge-card"), None, 100);
    assert_eq!(by_alias.await.unwrap(), report(3, false));
    for charge in &charges {
        assert_eq!(charge.status().await.unwrap(), TaskStatus::Cancelled);
    }
    let disjoint = service.cancel_pending(Some("test.pending.report"), Some("billing"), 100);
    assert_eq!(disjoint.await.unwrap(), report(0, false));
    let retired = Some("test.pending.retired");
    let first = service.cancel_pending(retired, None, 2).await.unwrap();
    assert_eq!(first, report(2, true));
    let rest = service.cancel_pending(retired, None, 1).await.unwrap();
    assert_eq!(
        rest,
        report(1, false),
        "exactly at the limit with nothing left"
    );
    assert_eq!(report_task.status().await.unwrap(), TaskStatus::Scheduled);
    assert_eq!(
        service.cancel_pending(None, None, 0).await,
        Err(TaskControlError::InvalidLimit)
    );
    let everything = service.cancel_pending(None, None, 1).await.unwrap();
    assert_eq!(everything, report(1, false));
    assert_eq!(report_task.status().await.unwrap(), TaskStatus::Cancelled);
    service.shutdown().await.unwrap();
    store.close().await.unwrap();
}

/// 写错的 `--name` 返回用法错误；存储里确有记录的未声明名正常放行。停在上界时结果带续接说明。
#[test]
fn cancel_pending_names_must_be_declared_or_stored_and_more_explains_how_to_continue() {
    let stored = ["test.pending.retired"];
    assert!(pending_name_known("test.pending.retired", &[], stored.into_iter()).is_ok());
    let error = pending_name_known("test.pending.retierd", &[], stored.into_iter()).unwrap_err();
    assert_eq!(error.code(), Some(USAGE_CODE));
    assert!(
        error.to_string().contains("test.pending.retierd"),
        "{error}"
    );
    let Output::Record(stopped) = pending_outcome(report(10_000, true)) else {
        panic!("a record");
    };
    assert!(stopped.notes()[0].contains("run the same command again"));
    let Output::Record(done) = pending_outcome(report(3, false)) else {
        panic!("a record");
    };
    assert!(done.notes().is_empty());
}
