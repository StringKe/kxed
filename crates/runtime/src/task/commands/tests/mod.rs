use super::cron::{listed, named_as, no_task_named, pick, scope};
use super::task::{above_max, backlog_table};
use super::{NOT_OPEN, command_service, dead_name_known, maintenance_service, process_local};
use crate::task::{
    CronScheduleId, CronScheduleInfo, CronSchedulePage, CronScheduleRow, DeadCensus, TaskBacklog,
    TaskMode, TaskRegisterError, TaskRegistration, TaskService, TaskSettings,
};
use kxed_core::command::{CommandExit, Output, USAGE_CODE};
use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, StatusCode};
use serde_json::json;

#[cfg(feature = "task-sqlite")]
mod dry_run;
#[cfg(feature = "task-sqlite")]
mod foreign;
#[cfg(feature = "task-sqlite")]
mod pending;

fn no_op(_: &TaskService) -> Result<(), TaskRegisterError> {
    Ok(())
}

fn storable() -> Option<TaskRegisterError> {
    None
}

static CHARGE: TaskRegistration = TaskRegistration {
    key: 1001,
    name: "Charge",
    explicit: true,
    aliases: &["ChargeCard"],
    source: "tests::Charge",
    version: 2,
    mode: TaskMode::Normal,
    queue: "billing",
    retry: crate::task::RetryPolicy::none(),
    dead_letter: false,
    encrypted: false,
    register: no_op,
    storage_refusal: storable,
};

static REPORT: TaskRegistration = TaskRegistration {
    key: 1002,
    name: "Report",
    explicit: true,
    aliases: &[],
    source: "tests::Report",
    version: 1,
    mode: TaskMode::MapReduce,
    queue: "default",
    retry: crate::task::RetryPolicy::none(),
    dead_letter: false,
    encrypted: false,
    register: no_op,
    storage_refusal: storable,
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
    let (table, unfinished) =
        backlog_table(&declared, &Default::default(), counts.clone(), None).unwrap();
    assert_eq!(unfinished, 10);
    assert_eq!(
        table.to_json(),
        json!([
            {"name": "Charge", "mode": "normal", "queue": "billing", "version": 2, "scheduled": 0, "queued": 3, "running": 0, "waiting": 0, "unfinished": 3},
            {"name": "Report", "mode": "map_reduce", "queue": "default", "version": 1, "scheduled": 0, "queued": 0, "running": 0, "waiting": 3, "unfinished": 3},
            {"name": "Removed", "mode": "undeclared", "queue": null, "version": null, "scheduled": 0, "queued": 4, "running": 0, "waiting": 0, "unfinished": 4},
        ])
    );
    let (by_alias, _) = backlog_table(
        &declared,
        &Default::default(),
        Vec::new(),
        Some("ChargeCard"),
    )
    .unwrap();
    assert_eq!(by_alias.rows().len(), 1);
    assert_eq!(by_alias.rows()[0][0].text(), "Charge");
    let (undeclared, _) =
        backlog_table(&declared, &Default::default(), counts, Some("Removed")).unwrap();
    assert_eq!(undeclared.rows()[0][1].text(), "undeclared");
}

/// `tasks.routes` 改投的 Normal Task 在 `queue` 列显示改投后的队列。
#[test]
fn task_list_queue_follows_routes() {
    let routes = std::collections::BTreeMap::from([("Charge".to_owned(), "bulk".to_owned())]);
    let (table, _) = backlog_table(&[&CHARGE], &routes, Vec::new(), None).unwrap();
    assert_eq!(table.rows()[0][2].text(), "bulk");
}

/// `--max` 只看所选声明折叠别名后的 `unfinished`：超过时表照常给出、以 1 退出，等于或低于阈值照常成功，JSON 文档不变。
#[test]
fn task_list_max_fails_only_when_the_declaration_is_above_it() {
    let counts = vec![backlog("Charge", 2, 0), backlog("ChargeCard", 1, 0)];
    let (table, unfinished) =
        backlog_table(&[&CHARGE], &Default::default(), counts, Some("Charge")).unwrap();
    assert_eq!(unfinished, 3);
    let document = table.to_json();
    for (max, failed) in [
        (None, false),
        (Some(3), false),
        (Some(4), false),
        (Some(2), true),
    ] {
        let output = above_max(table.clone(), unfinished, max);
        assert_eq!(output.is_failed(), failed, "{max:?}");
        assert_eq!(output.to_json(), document, "{max:?}");
    }
    let Output::Failed(over) = above_max(table, unfinished, Some(0)) else {
        panic!("above the threshold is a failed output");
    };
    let Output::Table(over) = *over else {
        panic!("the table is kept");
    };
    assert!(
        over.notes()[0].contains("more than --max 0"),
        "{:?}",
        over.notes()
    );
}

/// 写错的名字是用法错误并列出声明，不是一张空表。
#[test]
fn task_list_rejects_a_name_no_declaration_or_record_has() {
    let error = backlog_table(
        &[&CHARGE, &REPORT],
        &Default::default(),
        Vec::new(),
        Some("Chrage"),
    )
    .unwrap_err();
    assert_eq!(error.code(), Some(USAGE_CODE));
    let message = error.to_string();
    assert!(message.contains("Chrage"), "{message}");
    assert!(message.contains("Charge, Report"), "{message}");
}

/// 死信命令 `--name` 与 `task list --name` 校验口径一致：放行已注册声明名、别名及存储中存在死信的名称，拒绝未知名称。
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
    assert_eq!(error.code(), Some("task_shared_storage_required"));
    let message = error.to_string();
    assert!(message.contains("not open in this process"), "{message}");
    assert!(!message.contains("is not set"), "{message}");

    let service = TaskService::new(TaskSettings::default()).unwrap();
    let state = AppState::with_framework_state(service.clone()).unwrap();
    let ctx = AppCtx::new(state);
    let refused = command_service(&ctx)
        .err()
        .expect("an in-memory service is refused");
    assert_eq!(refused, error);
    assert_eq!(maintenance_service(&ctx).err(), Some(error.clone()));

    // 本地维护文件仅对 `down` 与 `up` 命令开放，其余运维命令仍拒绝无共享存储的执行。
    let directory = tempfile::tempdir().unwrap();
    service.attach_maintenance_file(directory.path().join("kxed-maintenance"));
    assert!(maintenance_service(&ctx).is_ok());
    assert_eq!(command_service(&ctx).err(), Some(error));
    service.shutdown().await.unwrap();
}

fn schedule(byte: u8, name: Option<&str>) -> CronScheduleInfo {
    CronScheduleInfo {
        id: CronScheduleId::from_bytes([byte; 16]),
        name: name.map(str::to_owned),
        label: None,
        description: None,
        expression: "0 0 * * * *".to_owned(),
        next_due: None,
        paused: false,
    }
}

fn id(byte: u8) -> CronScheduleId {
    CronScheduleId::from_bytes([byte; 16])
}

fn row(byte: u8, task: &str, declared: bool) -> CronScheduleRow {
    named_row(byte, task, declared, None)
}

fn named_row(byte: u8, task: &str, declared: bool, name: Option<&str>) -> CronScheduleRow {
    CronScheduleRow {
        task: task.to_owned(),
        declared,
        info: schedule(byte, name),
    }
}

/// `<task>/<name>` 的 task 是声明名或别名时只翻那一个声明；否则翻全部计划。
#[test]
fn cron_run_scopes_a_qualified_name_to_its_declaration() {
    let declared = [&CHARGE, &REPORT];
    assert_eq!(scope("Charge/nightly", &declared), Some("Charge"));
    assert_eq!(scope("ChargeCard/nightly", &declared), Some("Charge"));
    assert_eq!(scope("nightly", &declared), None);
    assert_eq!(scope("Removed/nightly", &declared), None);
}

/// 裸名字仅匹配有声明的计划；`<task>/<name>` 的 task 可为别名（行里写主名）或未声明计划存储名；含斜杠的计划名按整段匹配。
#[test]
fn cron_run_matches_bare_names_on_declared_rows_and_qualified_names_on_the_task_column() {
    let charge = named_row(1, "Charge", true, Some("nightly"));
    let removed = named_row(2, "Removed", false, Some("nightly"));
    let slashed = named_row(3, "Report", true, Some("eu/nightly"));
    assert!(named_as(&charge, "nightly", None));
    assert!(!named_as(&removed, "nightly", None));
    assert!(named_as(&charge, "ChargeCard/nightly", Some("Charge")));
    assert!(!named_as(&removed, "Charge/nightly", Some("Charge")));
    assert!(named_as(&removed, "Removed/nightly", None));
    assert!(!named_as(&charge, "Removed/nightly", None));
    assert!(named_as(&slashed, "eu/nightly", None));
}

#[test]
fn cron_run_picks_one_schedule_and_asks_for_the_task_when_names_collide() {
    let weekly = named_row(3, "Report", true, Some("weekly"));
    assert_eq!(pick(&[weekly], "weekly").unwrap(), id(3));
    let found = [
        named_row(1, "Charge", true, Some("nightly")),
        named_row(2, "Report", true, Some("nightly")),
    ];
    let ambiguous = pick(&found, "nightly").unwrap_err();
    assert_eq!(ambiguous.code(), Some(USAGE_CODE));
    let message = ambiguous.to_string();
    assert!(
        message.contains("Charge/nightly, Report/nightly"),
        "{message}"
    );
    let missing = pick(&[], "Report/hourly").unwrap_err();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    assert!(missing.to_string().contains("Report/hourly"), "{missing}");
}

/// `cron list --task` 收到既不是声明、存储里也没有计划的名字时是用法错误，并列出声明。
#[test]
fn cron_list_rejects_a_name_without_declaration_or_schedules_as_a_usage_error() {
    let error = no_task_named("Chrage");
    assert_eq!(error.code(), Some(USAGE_CODE));
    let message = error.to_string();
    assert!(message.contains("Chrage"), "{message}");
    assert!(message.contains("no Cron schedule"), "{message}");
}

/// 未声明计划与有声明的计划同表列出并标为 undeclared；空页与空表的文案不同。
#[test]
fn cron_list_marks_undeclared_schedules_and_tells_an_empty_page_from_an_empty_table() {
    let page = CronSchedulePage {
        rows: vec![row(1, "Charge", true), row(2, "Removed", false)],
        next: Some(id(2)),
    };
    let table = listed(page, false);
    assert_eq!(table.next(), Some(id(2).to_string().as_str()));
    let statuses: Vec<String> = table.rows().iter().map(|row| row[3].text()).collect();
    assert_eq!(statuses, ["declared", "undeclared"]);
    assert_eq!(table.rows()[1][2].text(), "Removed");
    assert_eq!(table.notes().len(), 1, "{:?}", table.notes());
    assert!(table.notes()[0].contains("undeclared"));

    let empty = || CronSchedulePage {
        rows: Vec::new(),
        next: None,
    };
    let nothing = listed(empty(), false);
    assert_eq!(nothing.empty_message(), "No Cron schedules.");
    assert!(nothing.notes().is_empty());
    let past_the_end = listed(empty(), true);
    assert_eq!(past_the_end.empty_message(), "No more Cron schedules.");
    assert!(past_the_end.notes().is_empty());
}
