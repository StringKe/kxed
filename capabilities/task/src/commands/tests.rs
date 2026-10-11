use super::cron::resolve;
use super::task::backlog_table;
use super::{command_service, dead_name_known, process_local, NOT_OPEN};
use crate::{
    CronScheduleId, CronScheduleInfo, DeadCensus, TaskBacklog, TaskDeclaration, TaskMode,
    TaskRegistrationError, TaskService, TaskSettings,
};
use kxed_core::command::{CommandExit, USAGE_CODE};
use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, StatusCode};
use serde_json::json;

fn no_op(_: &TaskService) -> Result<(), TaskRegistrationError> {
    Ok(())
}

static CHARGE: TaskDeclaration = TaskDeclaration {
    key: 1001,
    identity: "Charge",
    explicit: true,
    aliases: &["ChargeCard"],
    source: "tests::Charge",
    version: 2,
    mode: TaskMode::Normal,
    queue: "billing",
    register: no_op,
};

static REPORT: TaskDeclaration = TaskDeclaration {
    key: 1002,
    identity: "Report",
    explicit: true,
    aliases: &[],
    source: "tests::Report",
    version: 1,
    mode: TaskMode::MapReduce,
    queue: "default",
    register: no_op,
};

fn backlog(name: &str, queued: u64, mapping: u64) -> TaskBacklog {
    TaskBacklog {
        name: name.to_owned(),
        unfinished: queued + mapping,
        queued,
        mapping,
        ..TaskBacklog::default()
    }
}

#[test]
fn task_list_folds_alias_records_into_the_declaration_and_flags_unclaimed_names() {
    let declared = [&CHARGE, &REPORT];
    let counts = vec![
        backlog("Charge", 2, 0),
        backlog("ChargeCard", 1, 0),
        backlog("Report", 0, 3),
        backlog("Removed", 4, 0),
    ];
    let table = backlog_table(&declared, counts.clone(), None).unwrap();
    assert_eq!(
        table.to_json(),
        json!([
            {"name": "Charge", "mode": "normal", "queue": "billing", "version": 2, "scheduled": 0, "queued": 3, "running": 0, "waiting": 0, "unfinished": 3},
            {"name": "Report", "mode": "map_reduce", "queue": "default", "version": 1, "scheduled": 0, "queued": 0, "running": 0, "waiting": 3, "unfinished": 3},
            {"name": "Removed", "mode": "undeclared", "queue": null, "version": null, "scheduled": 0, "queued": 4, "running": 0, "waiting": 0, "unfinished": 4},
        ])
    );
    let by_alias = backlog_table(&declared, Vec::new(), Some("ChargeCard")).unwrap();
    assert_eq!(by_alias.rows().len(), 1);
    assert_eq!(by_alias.rows()[0][0].text(), "Charge");
    let undeclared = backlog_table(&declared, counts, Some("Removed")).unwrap();
    assert_eq!(undeclared.rows()[0][1].text(), "undeclared");
}

/// 写错的名字是用法错误并列出声明，不是一张空表。
#[test]
fn task_list_rejects_a_name_no_declaration_or_record_has() {
    let error = backlog_table(&[&CHARGE, &REPORT], Vec::new(), Some("Chrage")).unwrap_err();
    assert_eq!(error.code(), Some(USAGE_CODE));
    let message = error.to_string();
    assert!(message.contains("Chrage"), "{message}");
    assert!(message.contains("Charge, Report"), "{message}");
}

/// 死信命令的 `--name` 与 `task list --name` 同一口径：声明名、别名与存储里确有死信的旧名字放行，写错的名字是用法错误。
#[test]
fn dead_letter_names_must_be_declared_or_present_in_storage() {
    let declared = [&CHARGE, &REPORT];
    let census = vec![DeadCensus {
        name: "Removed".to_owned(),
        dead: 2,
    }];
    for name in ["Charge", "ChargeCard", "Report", "Removed"] {
        assert!(dead_name_known(name, &declared, &census).is_ok(), "{name}");
    }
    let error = dead_name_known("Chrage", &declared, &census).unwrap_err();
    assert_eq!(error.command_exit(), Some(CommandExit::Usage));
    let message = error.to_string();
    assert!(message.contains("Chrage"), "{message}");
    assert!(message.contains("Charge, Removed, Report"), "{message}");
}

/// 没有共享存储的进程里，读命令与写命令同一结论：503（退出 69），原因按实际判定写，不归到某个配置键没设。
#[tokio::test]
async fn commands_refuse_a_task_service_without_shared_storage() {
    let error = process_local(NOT_OPEN);
    assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(error.code(), Some("task_process_local"));
    let message = error.to_string();
    assert!(message.contains("not open in this process"), "{message}");
    assert!(!message.contains("is not set"), "{message}");

    let service = TaskService::new(TaskSettings::default()).unwrap();
    let state = AppState::with_framework_state(service.clone()).unwrap();
    let refused = command_service(&AppCtx::new(state))
        .err()
        .expect("an in-memory service is refused");
    assert_eq!(refused, error);
    service.shutdown().await.unwrap();
}

fn schedule(byte: u8, name: Option<&str>) -> CronScheduleInfo {
    CronScheduleInfo {
        id: CronScheduleId::from_bytes([byte; 16]),
        name: name.map(str::to_owned),
        expression: "0 0 * * * *".to_owned(),
        next_due: None,
    }
}

#[test]
fn cron_run_resolves_ids_names_and_task_qualified_names() {
    let schedules = vec![
        ("Charge", schedule(1, Some("nightly"))),
        ("Report", schedule(2, Some("nightly"))),
        ("Report", schedule(3, Some("weekly"))),
        ("Report", schedule(4, None)),
    ];
    let id = |byte| CronScheduleId::from_bytes([byte; 16]);
    assert_eq!(resolve(&schedules, "weekly").unwrap(), id(3));
    assert_eq!(resolve(&schedules, "Charge/nightly").unwrap(), id(1));
    assert_eq!(resolve(&schedules, &id(4).to_string()).unwrap(), id(4));
    let ambiguous = resolve(&schedules, "nightly").unwrap_err();
    assert_eq!(ambiguous.code(), Some(USAGE_CODE));
    assert!(ambiguous.to_string().contains("Charge/nightly"));
    let missing = resolve(&schedules, "hourly").unwrap_err();
    assert_eq!(missing.status(), kxed_core::StatusCode::NOT_FOUND);
}
