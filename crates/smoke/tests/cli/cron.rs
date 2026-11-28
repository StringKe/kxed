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

    // 计划 id 直接读那一条计划，不翻计划表。
    let id = schedule["id"].as_str().expect("schedule id").to_owned();
    let by_id = cli(&work, &["cron", "run", &id, "--json"]);
    by_id.expect_code(0);
    assert_eq!(by_id.json()["schedule"], id.as_str(), "{by_id}");
    service.wait_settled(3);
    let absent = cli(&work, &["cron", "run", &"0".repeat(32)]);
    absent.expect_code(1);
    assert!(absent.stderr.contains("was not found"), "{absent}");

    // 一页一条且后面没有计划：`next` 为 null，不指向空页；带着这一条的 id 续读是空页，文案与空表不同。
    let first = cli(&work, &["cron", "list", "--limit", "1", "--json"]);
    first.expect_code(0);
    let first = first.json();
    assert_eq!(rows(&first).len(), 1, "{first}");
    assert_eq!(rows(&first)[0]["status"], "declared", "{first}");
    assert!(first["next"].is_null(), "{first}");
    let listed = rows(&first)[0]["id"].as_str().expect("id").to_owned();
    let rest = cli(&work, &["cron", "list", "--after", &listed, "--json"]);
    rest.expect_code(0);
    let rest = rest.json();
    assert!(rows(&rest).is_empty(), "{rest}");
    assert!(rest["next"].is_null(), "{rest}");
    let past_the_end = cli(&work, &["cron", "list", "--after", &listed]);
    past_the_end.expect_code(0);
    assert!(
        past_the_end.stdout.contains("No more Cron schedules."),
        "{past_the_end}"
    );

    for name in ["no-such-schedule", "Setle/yearly"] {
        let unknown = cli(&work, &["cron", "run", name]);
        unknown.expect_code(1);
        assert!(unknown.stderr.contains(name), "{unknown}");
    }
    service.stop();
}
