//! 伪终端上的密码提示：提示之前到达的输入被丢弃，操作者一侧提前关闭时读不到密码，stdin 是终端而 stderr 被重定向时拒绝并且不读输入。

use super::{app, command, migrated, refused, text};
use kxed::testing::EVENT_LIMIT;
use nix::fcntl::{fcntl, FcntlArg, FdFlag, OFlag};
use nix::pty::openpty;
use std::fs::File;
use std::io::{Read, Write};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

const STALE: &[u8] = b"stale-one-long-pw\n";
const PASSWORD: &[u8] = b"real-password-xx\n";

/// 操作者一侧非阻塞，读得到终端写出的提示与回显；命令进程拿到的是 `terminal`。
struct Pty {
    operator: File,
    terminal: File,
}

fn pty() -> Pty {
    let pty = openpty(None, None).expect("open a pty");
    fcntl(&pty.master, FcntlArg::F_SETFL(OFlag::O_NONBLOCK)).expect("non-blocking operator");
    for fd in [&pty.master, &pty.slave] {
        fcntl(fd, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)).expect("close on exec");
    }
    Pty {
        operator: File::from(pty.master),
        terminal: File::from(pty.slave),
    }
}

fn create(directory: &std::path::Path, stdin: &File, stderr: Stdio) -> Child {
    command(directory, &["fly", "user", "create", "alice", "--json"])
        .stdin(Stdio::from(stdin.try_clone().expect("clone the terminal")))
        .stdout(Stdio::piped())
        .stderr(stderr)
        .spawn()
        .expect("spawn the command")
}

fn echoed_until(operator: &mut File, seen: &mut String, needle: &str) {
    let deadline = Instant::now() + EVENT_LIMIT;
    loop {
        let mut chunk = Vec::new();
        let _ = operator.read_to_end(&mut chunk);
        seen.push_str(&String::from_utf8_lossy(&chunk));
        if seen.contains(needle) {
            return;
        }
        assert!(Instant::now() < deadline, "no {needle:?}: {seen:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn exit_of(child: &mut Child) -> (Option<i32>, String) {
    let deadline = Instant::now() + EVENT_LIMIT;
    let status = loop {
        if let Some(status) = child.try_wait().expect("poll the command") {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("the command did not exit");
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let mut stdout = String::new();
    child
        .stdout
        .take()
        .expect("piped stdout")
        .read_to_string(&mut stdout)
        .expect("read stdout");
    (status.code(), stdout)
}

fn shown(directory: &std::path::Path) -> Option<i32> {
    app(directory, &["fly", "user", "show", "alice", "--json"], "")
        .status
        .code()
}

/// 提示之前已到达的一行在关回显时被丢弃，不会当成第一遍密码：等到提示出现再输入，两遍一致，账户建成且密码没有回显。
#[test]
fn input_that_arrived_before_the_prompt_is_discarded() {
    let directory = migrated();
    let Pty {
        mut operator,
        terminal,
    } = pty();
    operator.write_all(STALE).expect("type ahead");
    let mut child = create(
        directory.path(),
        &terminal,
        Stdio::from(terminal.try_clone().expect("clone the terminal")),
    );
    let mut seen = String::new();
    echoed_until(&mut operator, &mut seen, "Password (at least");
    operator.write_all(PASSWORD).expect("first answer");
    echoed_until(&mut operator, &mut seen, "Confirm password");
    operator.write_all(PASSWORD).expect("second answer");
    let (code, stdout) = exit_of(&mut child);
    assert_eq!(code, Some(0), "{seen:?}");
    let created: kxed::serde_json::Value = kxed::serde_json::from_str(&stdout).expect("JSON");
    assert_eq!(created["username"], "alice", "{created}");
    let mut rest = Vec::new();
    let _ = operator.read_to_end(&mut rest);
    seen.push_str(&String::from_utf8_lossy(&rest));
    assert!(!seen.contains("real-password"), "{seen:?}");
}

/// 驱动程序在命令启动前写完答案并立即关闭操作者一侧：答案在提示之前到达被丢弃，其后读到的是没有输入，命令以 64 结束且不建账户。
#[test]
fn a_driver_that_answers_and_closes_before_the_prompt_creates_nothing() {
    let directory = migrated();
    let Pty {
        mut operator,
        terminal,
    } = pty();
    operator
        .write_all(&[PASSWORD, PASSWORD].concat())
        .expect("answer ahead");
    let mut child = create(
        directory.path(),
        &terminal,
        Stdio::from(terminal.try_clone().expect("clone the terminal")),
    );
    drop(operator);
    drop(terminal);
    let (code, stdout) = exit_of(&mut child);
    assert_eq!(code, Some(64));
    assert!(stdout.is_empty(), "{stdout}");
    assert_eq!(shown(directory.path()), Some(1));
}

/// stdin 是终端而 stderr 被重定向：命令以 64 拒绝并说明原因，终端上已到达的一行没有被读走，也没有账户建成。
#[test]
fn a_redirected_stderr_is_refused_without_reading_the_terminal() {
    let directory = migrated();
    let Pty {
        mut operator,
        mut terminal,
    } = pty();
    operator.write_all(PASSWORD).expect("type ahead");
    let child = create(directory.path(), &terminal, Stdio::piped());
    let output = child.wait_with_output().expect("the command exits");
    refused(&output, 64, "stderr");
    assert!(output.stdout.is_empty(), "{}", text(&output.stdout));

    fcntl(&terminal, FcntlArg::F_SETFL(OFlag::O_NONBLOCK)).expect("non-blocking terminal");
    let mut left = [0u8; 64];
    let read = terminal.read(&mut left).expect("the line is still queued");
    assert_eq!(&left[..read], PASSWORD);
    assert_eq!(shown(directory.path()), Some(1));
}
