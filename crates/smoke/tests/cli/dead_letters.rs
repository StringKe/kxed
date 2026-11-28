//! 死信闭环：服务进程产生死信，命令进程列出、重放与清除，重放出的 Task 由服务进程执行。

use crate::service::Service;
use crate::support::{cli, rows, until, Workdir, REFUND, TASK};
use kxed::serde_json::Value;

/// 全部声明的死信，`--all` 读到底。
fn every_dead_letter(work: &Workdir) -> Value {
    let listed = cli(work, &["task", "dead", "list", "--all", "--json"]);
    listed.expect_code(0);
    listed.json()
}

fn names_of(page: &Value) -> Vec<&str> {
    rows(page)
        .iter()
        .map(|row| row["name"].as_str().expect("name is text"))
        .collect()
}

fn dead_page(work: &Workdir, extra: &[&str]) -> Value {
    let mut args = vec!["task", "dead", "list", "--name", TASK, "--json"];
    args.extend_from_slice(extra);
    let listed = cli(work, &args);
    listed.expect_code(0);
    listed.json()
}

fn ids_of(page: &Value) -> Vec<String> {
    rows(page)
        .iter()
        .map(|row| row["id"].as_str().expect("id is text").to_owned())
        .collect()
}

#[test]
fn dead_letters_are_listed_retried_and_purged_from_the_command_line() {
    let work = Workdir::create();
    let service = Service::start(&work, &[], &[]);
    service.set_ledger(false);
    let mut ids: Vec<String> = (1..=3).map(|order| service.settle(order)).collect();
    ids.sort();

    let mut page = Value::Null;
    until("three dead letters", || {
        page = dead_page(&work, &[]);
        rows(&page).len() == 3
    });
    assert!(page["next"].is_null(), "{page}");
    let mut listed = ids_of(&page);
    listed.sort();
    assert_eq!(listed, ids);
    for row in rows(&page) {
        assert_eq!(row["name"], TASK, "{row}");
        assert!(row["failed_at_ms"].is_u64(), "{row}");
        assert!(
            row["message"].to_string().contains("ledger is closed"),
            "{row}"
        );
    }

    let first = dead_page(&work, &["--limit", "1"]);
    assert_eq!(rows(&first).len(), 1, "{first}");
    let cursor = first["next"].as_str().expect("a next cursor").to_owned();
    let second = dead_page(&work, &["--limit", "1", "--after", &cursor]);
    assert_eq!(rows(&second).len(), 1, "{second}");
    assert_ne!(ids_of(&first), ids_of(&second));
    let all = dead_page(&work, &["--limit", "1", "--all"]);
    assert_eq!(rows(&all).len(), 3, "{all}");
    assert!(all["next"].is_null(), "{all}");

    let oversized = cli(&work, &["task", "dead", "list", "--limit", "9999"]);
    oversized.expect_code(64);
    assert!(oversized.stderr.contains("1..=256"), "{oversized}");
    let text = cli(&work, &["task", "dead", "list"]);
    text.expect_code(0);
    assert!(text.stdout.starts_with("ID"), "{text}");
    for id in &ids {
        assert!(text.stdout.contains(id.as_str()), "{text}");
    }

    service.set_ledger(true);
    cli(&work, &["task", "dead", "retry"]).expect_code(64);
    cli(&work, &["task", "dead", "retry", "--name", TASK]).expect_code(64);
    let retried = cli(&work, &["task", "dead", "retry", &ids[0], "--json"]);
    retried.expect_code(0);
    let retried = retried.json();
    let row = &rows(&retried)[0];
    assert_eq!(row["old_id"], ids[0].as_str(), "{retried}");
    assert!(
        row["new_id"].is_string() && row["new_id"] != row["old_id"],
        "{retried}"
    );
    assert!(row["error"].is_null(), "{retried}");
    assert_eq!(retried["retried"], 1, "{retried}");
    service.wait_settled(1);

    // 已重投过的 id 已离开死信表：该行带 error，结果照常输出到 stdout，命令以退出码 1 结束。
    let stale = cli(&work, &["task", "dead", "retry", &ids[0], "--json"]);
    stale.expect_code(1);
    let stale = stale.json();
    let failed = &rows(&stale)[0];
    assert_eq!(failed["old_id"], ids[0].as_str(), "{stale}");
    assert!(
        failed["new_id"].is_null() && failed["error"].is_string(),
        "{stale}"
    );
    assert_eq!(stale["retried"], 0, "{stale}");

    let refused = cli(&work, &["task", "dead", "purge", &ids[1]]);
    refused.expect_code(64);
    assert!(refused.stderr.contains("--force"), "{refused}");
    assert_eq!(rows(&dead_page(&work, &[])).len(), 2);
    let purged = cli(
        &work,
        &["task", "dead", "purge", &ids[1], "--force", "--json"],
    );
    purged.expect_code(0);
    assert_eq!(purged.json()["purged"], 1, "{purged}");

    let replayed = cli(
        &work,
        &["task", "dead", "retry", "--all", "--name", TASK, "--json"],
    );
    replayed.expect_code(0);
    let replayed = replayed.json();
    let olds: Vec<_> = rows(&replayed)
        .iter()
        .map(|row| row["old_id"].clone())
        .collect();
    assert_eq!(olds, [ids[2].as_str()], "{replayed}");
    service.wait_settled(2);

    assert!(rows(&dead_page(&work, &[])).is_empty());
    let empty = cli(&work, &["task", "dead", "list"]);
    empty.expect_code(0);
    assert_eq!(empty.stdout.trim_end(), "No dead letters.", "{empty}");
    service.stop();
}

/// `purge --all --name` 只清这个声明的死信，另一个声明的一条不少；不带 `--name` 再清掉其余全部。
#[test]
fn purge_all_clears_one_declaration_and_then_every_dead_letter() {
    let work = Workdir::create();
    let service = Service::start(&work, &[], &[]);
    service.set_ledger(false);
    for order in 1..=3 {
        service.settle(order);
    }
    let mut refunds: Vec<String> = (1..=2).map(|order| service.refund(order)).collect();
    refunds.sort();
    until("five dead letters", || {
        rows(&every_dead_letter(&work)).len() == 5
    });

    let unconfirmed = cli(&work, &["task", "dead", "purge", "--all", "--name", TASK]);
    unconfirmed.expect_code(64);
    assert!(unconfirmed.stderr.contains("--force"), "{unconfirmed}");
    let mistyped = cli(
        &work,
        &[
            "task", "dead", "purge", "--all", "--name", "Settel", "--force",
        ],
    );
    mistyped.expect_code(64);
    assert!(mistyped.stderr.contains(TASK), "{mistyped}");
    assert_eq!(rows(&every_dead_letter(&work)).len(), 5);

    let named = cli(
        &work,
        &[
            "task", "dead", "purge", "--all", "--name", TASK, "--force", "--json",
        ],
    );
    named.expect_code(0);
    assert_eq!(named.json()["purged"], 3, "{named}");
    let left = every_dead_letter(&work);
    assert_eq!(names_of(&left), [REFUND, REFUND], "{left}");
    let mut kept = ids_of(&left);
    kept.sort();
    assert_eq!(kept, refunds, "{left}");
    assert!(left["next"].is_null(), "{left}");

    let rest = cli(
        &work,
        &["task", "dead", "purge", "--all", "--force", "--json"],
    );
    rest.expect_code(0);
    assert_eq!(rest.json()["purged"], 2, "{rest}");
    assert!(rows(&every_dead_letter(&work)).is_empty());
    let nothing = cli(
        &work,
        &["task", "dead", "purge", "--all", "--force", "--json"],
    );
    nothing.expect_code(0);
    assert_eq!(nothing.json()["purged"], 0, "{nothing}");
    service.stop();
}
