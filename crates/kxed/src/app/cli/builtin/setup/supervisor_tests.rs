#![cfg(unix)]

use super::supervisor::{run_with_shutdown, SupervisorOptions, SupervisorOutcome};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const POLL_STEP: Duration = Duration::from_millis(15);
const READY_DEADLINE: Duration = Duration::from_secs(3);
const BACKOFF_ENTER_SETTLE: Duration = Duration::from_millis(40);
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(2);

fn base_options(workdir: PathBuf, serve_script: &str) -> SupervisorOptions {
    SupervisorOptions {
        program: PathBuf::from("/bin/sh"),
        check_args: vec!["-c".to_owned(), "exit 0".to_owned()],
        serve_args: vec!["-c".to_owned(), serve_script.to_owned()],
        workdir,
        pid_file: None,
        backoff: Duration::from_millis(20),
        max_backoff: Duration::from_millis(80),
        stable_reset: Duration::from_secs(60),
        stop_grace: Duration::from_secs(5),
        max_restarts: Some(2),
        skip_check: true,
    }
}

#[tokio::test]
async fn supervisor_stops_with_config_invalid_when_preflight_check_fails() {
    let dir = tempfile::tempdir().expect("tempdir");
    let marker = dir.path().join("serve-started");
    let mut options = base_options(
        dir.path().to_path_buf(),
        &format!("touch '{}'", marker.display()),
    );
    options.skip_check = false;
    options.check_args = vec!["-c".to_owned(), "exit 78".to_owned()];

    let outcome = run_with_shutdown(options, std::future::pending())
        .await
        .expect("preflight 78 returns typed outcome");
    assert_eq!(outcome, SupervisorOutcome::ConfigInvalid);
    assert!(
        !marker.exists(),
        "serve must not spawn when preflight check fails"
    );
}

#[tokio::test]
async fn supervisor_does_not_restart_when_child_exits_with_code_78() {
    let dir = tempfile::tempdir().expect("tempdir");
    let counter = dir.path().join("runs");
    let script = format!("echo x >> '{}'; exit 78", counter.display());
    let options = base_options(dir.path().to_path_buf(), &script);

    let outcome = run_with_shutdown(options, std::future::pending())
        .await
        .expect("child exit 78 returns typed outcome");
    assert_eq!(outcome, SupervisorOutcome::ConfigInvalid);
    let runs = std::fs::read_to_string(&counter).expect("runs file");
    assert_eq!(runs.lines().count(), 1);
}

#[tokio::test]
async fn supervisor_backs_off_and_stops_after_max_restarts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let counter = dir.path().join("runs");
    let script = format!("echo x >> '{}'; exit 1", counter.display());
    let mut options = base_options(dir.path().to_path_buf(), &script);
    options.backoff = Duration::from_millis(30);
    options.max_backoff = Duration::from_millis(120);
    options.max_restarts = Some(2);

    let started = Instant::now();
    let error = run_with_shutdown(options, std::future::pending())
        .await
        .expect_err("exceeding max-restarts returns error");
    assert!(error.to_string().contains("--max-restarts=2"), "{error}");
    let runs = std::fs::read_to_string(&counter).expect("runs file");
    assert_eq!(runs.lines().count(), 3, "1 initial run + 2 restarts");
    assert!(
        started.elapsed() >= Duration::from_millis(80),
        "expected backoff sleeps (~30ms + ~60ms), elapsed {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn supervisor_forwards_sigterm_to_child_and_exits_cleanly() {
    let dir = tempfile::tempdir().expect("tempdir");
    let ready = dir.path().join("ready");
    let trapped = dir.path().join("trapped");
    let script = format!(
        "trap 'echo term > \"{}\"; exit 0' TERM; touch '{}'; while true; do sleep 1; done",
        trapped.display(),
        ready.display()
    );
    let options = base_options(dir.path().to_path_buf(), &script);
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();

    let handle = tokio::spawn(async move {
        run_with_shutdown(options, async move {
            let _ = rx.await;
        })
        .await
    });

    let deadline = Instant::now() + READY_DEADLINE;
    while !ready.exists() {
        assert!(Instant::now() < deadline, "child never became ready");
        tokio::time::sleep(POLL_STEP).await;
    }
    let _ = tx.send(());

    let outcome = handle
        .await
        .expect("task join")
        .expect("clean shutdown returns Stopped");
    assert_eq!(outcome, SupervisorOutcome::Stopped);
    assert_eq!(
        std::fs::read_to_string(&trapped)
            .expect("trap marker")
            .trim(),
        "term"
    );
}

#[tokio::test]
async fn supervisor_writes_pid_file_atomically_and_removes_it_on_exit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pid_file = dir.path().join("run/kxed.pid");
    let observed = dir.path().join("observed-pid");
    let script = format!(
        "cat '{}' > '{}'; exit 0",
        pid_file.display(),
        observed.display()
    );
    let mut options = base_options(dir.path().to_path_buf(), &script);
    options.pid_file = Some(pid_file.clone());

    let outcome = run_with_shutdown(options, std::future::pending())
        .await
        .expect("clean exit 0");
    assert_eq!(outcome, SupervisorOutcome::Stopped);
    let written_pid = std::fs::read_to_string(&observed).expect("observed pid");
    assert_eq!(written_pid.trim(), std::process::id().to_string());
    assert!(
        !pid_file.exists(),
        "pid file must be removed when supervisor exits"
    );
}

#[tokio::test]
async fn supervisor_exits_immediately_when_shutdown_arrives_during_backoff() {
    let dir = tempfile::tempdir().expect("tempdir");
    let counter = dir.path().join("runs");
    let script = format!("echo x >> '{}'; exit 1", counter.display());
    let mut options = base_options(dir.path().to_path_buf(), &script);
    options.backoff = Duration::from_secs(30);
    options.max_backoff = Duration::from_secs(30);
    options.max_restarts = Some(5);

    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let handle = tokio::spawn(async move {
        run_with_shutdown(options, async move {
            let _ = rx.await;
        })
        .await
    });

    let deadline = Instant::now() + READY_DEADLINE;
    while !counter.exists() {
        assert!(Instant::now() < deadline, "first run never executed");
        tokio::time::sleep(POLL_STEP).await;
    }
    tokio::time::sleep(BACKOFF_ENTER_SETTLE).await;
    let started = Instant::now();
    let _ = tx.send(());

    let outcome = handle.await.expect("join").expect("clean stop");
    assert_eq!(outcome, SupervisorOutcome::Stopped);
    assert!(
        started.elapsed() < SHUTDOWN_LIMIT,
        "shutdown during backoff should not wait 30s"
    );
}
