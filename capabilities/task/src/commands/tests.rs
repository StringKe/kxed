use super::cron::{merged, pick, scope};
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

fn id(byte: u8) -> CronScheduleId {
    CronScheduleId::from_bytes([byte; 16])
}

/// `<task>/<name>` 只翻那一个声明（别名解析到声明），裸名字翻全部；斜杠前不是声明时整段是计划名。
#[test]
fn cron_run_scopes_a_qualified_name_to_its_declaration() {
    let declared = [&CHARGE, &REPORT];
    assert_eq!(
        scope("Charge/nightly", &declared),
        (vec!["Charge"], "nightly")
    );
    assert_eq!(
        scope("ChargeCard/nightly", &declared),
        (vec!["Charge"], "nightly")
    );
    let every = vec!["Charge", "Report"];
    assert_eq!(scope("nightly", &declared), (every.clone(), "nightly"));
    assert_eq!(scope("eu/nightly", &declared), (every, "eu/nightly"));
}

#[test]
fn cron_run_picks_one_schedule_and_asks_for_the_task_when_names_collide() {
    assert_eq!(
        pick(&[("Report", id(3))], "weekly", "weekly").unwrap(),
        id(3)
    );
    let found = [("Charge", id(1)), ("Report", id(2))];
    let ambiguous = pick(&found, "nightly", "nightly").unwrap_err();
    assert_eq!(ambiguous.code(), Some(USAGE_CODE));
    let message = ambiguous.to_string();
    assert!(
        message.contains("Charge/nightly, Report/nightly"),
        "{message}"
    );
    let missing = pick(&[], "Report/hourly", "hourly").unwrap_err();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    assert!(missing.to_string().contains("Report/hourly"), "{missing}");
}

/// 各声明的一页按 id 归并：一页取 id 最小的几条，游标是最后一条的 id，没有更多时不给游标。
#[test]
fn cron_list_merges_declarations_by_id_and_continues_from_the_last_row() {
    let rows = || {
        vec![
            ("Report", schedule(4, None)),
            ("Charge", schedule(1, Some("nightly"))),
            ("Report", schedule(2, Some("nightly"))),
            ("Charge", schedule(3, Some("weekly"))),
        ]
    };
    let ids = |page: &[(&'static str, CronScheduleInfo)]| -> Vec<CronScheduleId> {
        page.iter().map(|(_, info)| info.id).collect()
    };
    let (first, next) = merged(rows(), false, 2);
    assert_eq!(ids(&first), [id(1), id(2)]);
    assert_eq!(first[0].0, "Charge");
    assert_eq!(next, Some(id(2)));
    let (all, next) = merged(rows(), false, 4);
    assert_eq!(ids(&all), [id(1), id(2), id(3), id(4)]);
    assert_eq!(next, None);
    // 某个声明读满了一页：行数没超过上限也给出游标，下一页可能为空。
    let (full, next) = merged(rows(), true, 4);
    assert_eq!(ids(&full).len(), 4);
    assert_eq!(next, Some(id(4)));
    assert_eq!(merged(Vec::new(), false, 4), (Vec::new(), None));
}
