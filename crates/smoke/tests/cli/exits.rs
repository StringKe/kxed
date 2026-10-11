//! 命令体的失败结局与退出码：panic 是 70，服务不可用与内存 SQLite 的 Task 存储是 69，`?` 带出的错误以 1 退出且原因写在 `error:` 行。

use crate::support::{cli, cli_with, Outcome, Workdir};
use kxed::serde_json::{self, Value};

/// `--json` 下错误是 stderr 上的一行 JSON 文档；同一个流里还有日志行，按文档的开头找它。
fn json_error(outcome: &Outcome) -> Value {
    let line = outcome
        .stderr
        .lines()
        .find(|line| line.starts_with("{\"error\""))
        .unwrap_or_else(|| panic!("no JSON error document on stderr: {outcome}"));
    let document: Value = serde_json::from_str(line)
        .unwrap_or_else(|error| panic!("the error line is not JSON ({error}): {outcome}"));
    document["error"].clone()
}

#[test]
fn a_panicking_command_shuts_down_and_exits_70() {
    let work = Workdir::create();
    let crashed = cli(&work, &["smoke", "crash"]);
    crashed.expect_code(70);
    assert!(crashed.stdout.is_empty(), "{crashed}");
    assert!(
        crashed
            .stderr
            .contains("error: command \"smoke crash\" panicked"),
        "{crashed}"
    );
    assert!(
        !work.addr_file().exists(),
        "a command never writes the address file"
    );

    let json = cli(&work, &["smoke", "crash", "--json"]);
    json.expect_code(70);
    let error = json_error(&json);
    assert_eq!(error["exit"], 70, "{json}");
    assert_eq!(error["code"], "panic", "{json}");
}

#[test]
fn an_unavailable_command_exits_69() {
    let work = Workdir::create();
    let refused = cli(&work, &["smoke", "refuse"]);
    refused.expect_code(69);
    assert!(refused.stdout.is_empty(), "{refused}");
    assert!(
        refused.stderr.contains("error: the smoke ledger is closed"),
        "{refused}"
    );

    let json = cli(&work, &["smoke", "refuse", "--json"]);
    json.expect_code(69);
    let error = json_error(&json);
    assert_eq!(error["exit"], 69, "{json}");
    assert_eq!(error["code"], "unavailable", "{json}");
    assert_eq!(error["message"], "the smoke ledger is closed", "{json}");
}

/// 应用有 Task 声明时内存 SQLite 照常打开，但每个进程各一份：读命令与写命令都以 69 拒绝，不输出自己的空库。
#[test]
fn task_commands_refuse_an_in_memory_sqlite_storage() {
    let work = Workdir::create();
    let memory = [("KXED__TASKS__STORAGE__URL", "sqlite::memory:")];
    for argv in [
        &["task", "list"][..],
        &["task", "dead", "purge", "--all", "--force"][..],
        &["cron", "list"][..],
        &["stat"][..],
    ] {
        let refused = cli_with(&work, argv, &memory);
        refused.expect_code(69);
        assert!(refused.stdout.is_empty(), "{argv:?}: {refused}");
        assert!(
            refused
                .stderr
                .contains("error: Task storage is an in-memory SQLite database"),
            "{argv:?}: {refused}"
        );
    }
    let json = cli_with(&work, &["task", "list", "--json"], &memory);
    json.expect_code(69);
    assert_eq!(json_error(&json)["code"], "task_process_local", "{json}");
}

#[test]
fn an_error_returned_with_the_question_mark_shows_its_cause() {
    let work = Workdir::create();
    let missing = work.path().join("missing.csv");
    let path = missing.to_str().expect("utf-8 path");
    let failed = cli(&work, &["smoke", "read", path]);
    failed.expect_code(1);
    assert!(failed.stderr.contains("error: No such file"), "{failed}");
    assert!(!failed.stderr.contains("error: internal error"), "{failed}");

    let json = cli(&work, &["smoke", "read", path, "--json"]);
    json.expect_code(1);
    let message = json_error(&json)["message"].to_string();
    assert!(message.contains("No such file"), "{json}");

    std::fs::write(&missing, b"7 bytes").expect("write the file");
    let read = cli(&work, &["smoke", "read", path, "--json"]);
    read.expect_code(0);
    assert_eq!(read.json()["bytes"], 7, "{read}");
}
