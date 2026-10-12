//! 网络型 Task 存储不可达时命令进程的结局：已关闭的端口立即拒绝连接，只监听不应答的端口耗尽 `tasks.storage.startup_timeout`，
//! 两种都以 69 结束。驱动由 kxed-smoke 的 `task-postgres`、`task-mysql` 与 `task-redis` feature 编入，用例只用回环端口，不需要真实的库。

use crate::support::{cli_with, json_error, Workdir};
use std::net::{Ipv4Addr, TcpListener};

/// 应答不会到来，等待由它截止；缺省的 10 秒只会让用例变慢。
const STARTUP_TIMEOUT: (&str, &str) = ("KXED__TASKS__STORAGE__STARTUP_TIMEOUT", "1s");

fn listener() -> TcpListener {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind a loopback port")
}

fn port_of(listener: &TcpListener) -> u16 {
    listener.local_addr().expect("local address").port()
}

/// 读命令与启动档业务命令都以 69 结束，stdout 没有内容，`--json` 的错误文档写出 `exit` 69。
fn expect_unavailable(url: &str) {
    let work = Workdir::create();
    let storage = [("KXED__TASKS__STORAGE__URL", url), STARTUP_TIMEOUT];
    for argv in [&["task", "list"][..], &["smoke", "settle", "7"][..]] {
        let failed = cli_with(&work, argv, &storage);
        failed.expect_code(69);
        assert!(failed.stdout.is_empty(), "{argv:?}: {failed}");
        assert!(
            failed
                .stderr
                .lines()
                .any(|line| line.starts_with("error: ")),
            "{argv:?}: no error line: {failed}"
        );
    }
    let json = cli_with(&work, &["task", "list", "--json"], &storage);
    json.expect_code(69);
    assert!(json.stdout.is_empty(), "{json}");
    let error = json_error(&json);
    assert_eq!(error["exit"], 69, "{json}");
    assert!(error["message"].is_string(), "{json}");
}

/// `url` 取一个回环端口，返回完整的存储 URL。先指向刚关闭的端口，再指向只监听不应答的端口。
fn refused_then_silent(url: impl Fn(u16) -> String) {
    let closed = port_of(&listener());
    expect_unavailable(&url(closed));
    let silent = listener();
    expect_unavailable(&url(port_of(&silent)));
}

#[cfg(feature = "task-postgres")]
#[test]
fn a_command_exits_69_when_postgres_task_storage_is_unreachable() {
    refused_then_silent(|port| format!("postgres://kxed:kxed@127.0.0.1:{port}/kxed"));
}

#[cfg(feature = "task-mysql")]
#[test]
fn a_command_exits_69_when_mysql_task_storage_is_unreachable() {
    refused_then_silent(|port| format!("mysql://kxed:kxed@127.0.0.1:{port}/kxed"));
}

#[cfg(feature = "task-redis")]
#[test]
fn a_command_exits_69_when_redis_task_storage_is_unreachable() {
    refused_then_silent(|port| format!("redis://127.0.0.1:{port}"));
}
