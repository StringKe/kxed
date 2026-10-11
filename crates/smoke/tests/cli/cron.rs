//! `cron list` 读服务进程登记的计划；`cron run` 提交的 Task 由服务进程执行，且不推进计划的下次触发时间。

use crate::service::Service;
use crate::support::{cli, row_where, rows, until, Workdir, CRON_NAME, TASK};
use kxed::serde_json::Value;

fn schedules(work: &Workdir) -> Value {
    let listed = cli(work, &["cron", "list", "--json"]);
    listed.expect_code(0);
    listed.json()
}

#[test]
fn a_named_schedule_is_listed_and_run_once_without_moving_its_cursor() {
    let work = Workdir::create();
    let service = Service::start(&work, &[], &[]);
    let mut listed = Value::Null;
    until("the service registers its Cron", || {
        listed = schedules(&work);
        row_where(&listed, "name", CRON_NAME).is_some()
    });
    let schedule = row_where(&listed, "name", CRON_NAME)
        .expect("the yearly schedule")
        .clone();
    assert_eq!(schedule["task"], TASK, "{listed}");
    assert!(schedule["id"].is_string(), "{listed}");
    assert!(schedule["expression"].is_string(), "{listed}");
    let next_due = schedule["next_due_ms"].as_u64().expect("next_due_ms");

    let filtered = cli(&work, &["cron", "list", "--task", TASK, "--json"]);
    filtered.expect_code(0);
    let filtered = filtered.json();
    assert!(!rows(&filtered).is_empty(), "{filtered}");
    assert!(
        rows(&filtered).iter().all(|row| row["task"] == TASK),
        "{filtered}"
    );

    let mistyped = cli(&work, &["cron", "list", "--task", "Setle"]);
    mistyped.expect_code(64);
    assert!(mistyped.stderr.contains(TASK), "{mistyped}");

    let submitted = cli(&work, &["cron", "run", CRON_NAME, "--json"]);
    submitted.expect_code(0);
    let submitted = submitted.json();
    assert_eq!(submitted["schedule"], schedule["id"], "{submitted}");
    assert!(submitted["task_id"].is_string(), "{submitted}");
    service.wait_settled(1);
    let qualified = format!("{TASK}/{CRON_NAME}");
    cli(&work, &["cron", "run", &qualified]).expect_code(0);
    service.wait_settled(2);

    let after = schedules(&work);
    let schedule = row_where(&after, "name", CRON_NAME).expect("the yearly schedule");
    assert_eq!(
        schedule["next_due_ms"].as_u64(),
        Some(next_due),
        "cron run moved the cursor: {after}"
    );

    let unknown = cli(&work, &["cron", "run", "no-such-schedule"]);
    unknown.expect_code(1);
    assert!(unknown.stderr.contains("no-such-schedule"), "{unknown}");
    service.stop();
}
