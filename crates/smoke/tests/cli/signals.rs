//! 命令进程的日志只进 stderr，stdout 保持一份可解析的结果；执行中收到停机信号时停机并退出 130。

use crate::support::{
    cli, cli_with, Running, Workdir, DRAIN_STALLED, HOLD_MARKER, INFO_LINE, STALL_ENV,
    START_STALLED,
};

#[test]
fn command_logs_go_to_stderr_and_keep_json_stdout_parseable() {
    let work = Workdir::create();
    let quiet = cli(&work, &["smoke", "settle", "1", "--json"]);
    quiet.expect_code(0);
    assert!(
        !quiet.stderr.contains(INFO_LINE),
        "info is below the default warn level: {quiet}"
    );
    assert!(quiet.json()["task_id"].is_string(), "{quiet}");

    for (args, env) in [
        (&["smoke", "settle", "2", "--json", "-v"][..], &[][..]),
        (
            &["smoke", "settle", "3", "--json"][..],
            &[("RUST_LOG", "info")][..],
        ),
    ] {
        let logged = cli_with(&work, args, env);
        logged.expect_code(0);
        assert!(logged.stderr.contains(INFO_LINE), "{logged}");
        assert!(!logged.stdout.contains(INFO_LINE), "{logged}");
        logged.json();
    }
}

#[test]
fn a_stop_signal_during_a_command_shuts_down_and_exits_130() {
    for signal in ["-INT", "-TERM"] {
        let work = Workdir::create();
        let mut holding = Running::spawn(&work, &["smoke", "hold"], &[]);
        holding.wait_for_log(HOLD_MARKER);
        holding.signal(signal);
        let status = holding.wait();
        assert_eq!(status.code(), Some(130), "{signal}: {}", holding.output());
        assert!(!work.addr_file().exists(), "{signal}");
    }
}

/// plugin 还卡在 `start` 里时收到信号：启动回滚，命令体没有执行，进程以 130 退出。
#[test]
fn a_stop_signal_during_command_startup_rolls_back_and_exits_130() {
    let work = Workdir::create();
    let mut starting = Running::spawn(&work, &["smoke", "hold"], &[(STALL_ENV, "start")]);
    starting.wait_for_log(START_STALLED);
    starting.signal("-TERM");
    let status = starting.wait();
    assert_eq!(status.code(), Some(130), "{}", starting.output());
    assert!(
        !starting.output().contains(HOLD_MARKER),
        "the command body ran: {}",
        starting.output()
    );
    assert!(
        starting
            .output()
            .contains("interrupted by a shutdown signal"),
        "{}",
        starting.output()
    );
}

/// 停机卡住时第二个信号立即结束进程，不再等收尾：退出码是强制退出的 1，不是 130。
#[test]
fn a_second_signal_forces_a_stalled_command_shutdown_to_exit() {
    let work = Workdir::create();
    let mut holding = Running::spawn(&work, &["smoke", "hold"], &[(STALL_ENV, "drain")]);
    holding.wait_for_log(HOLD_MARKER);
    holding.signal("-TERM");
    holding.wait_for_log(DRAIN_STALLED);
    holding.signal("-TERM");
    let status = holding.wait();
    assert_eq!(status.code(), Some(1), "{}", holding.output());
}
