//! 真实的第二个进程：子进程以同一个 SQLite 文件库启动服务进程，把 200 个 scope 的结论写进文件，
//! 再等到父进程写下的覆盖生效后写一行 `converged`。证明分桶与进程无关，重读不经 Event 也能收敛。

use crate::support::{serving, sqlite, until_async};
use kxed_plugin_features::{AppCtxFeatures, Features};
use std::path::Path;
use std::process::{Child, Command};

const DATABASE: &str = "KXED_TEST_FEATURES_CHILD_DATABASE_URL";
const REPORT: &str = "KXED_TEST_FEATURES_CHILD_REPORT";
const CONVERGED: &str = "converged";

fn line(decided: &[bool]) -> String {
    decided
        .iter()
        .map(|active| if *active { '1' } else { '0' })
        .collect()
}

async fn decisions(features: &Features) -> Vec<bool> {
    let mut decided = Vec::new();
    for n in 0..200 {
        decided.push(
            features
                .is_active("beta", &format!("user:{n}"))
                .await
                .unwrap(),
        );
    }
    decided
}

/// 父进程以 `--exact processes::judge_entry` 重新执行本测试二进制；单独运行时缺变量即失败。
#[tokio::test]
#[ignore = "child process entry of a_second_process_reaches_the_same_conclusions"]
async fn judge_entry() {
    let url = std::env::var(DATABASE)
        .expect("KXED_TEST_FEATURES_CHILD_DATABASE_URL is set by the parent test");
    let report =
        std::env::var(REPORT).expect("KXED_TEST_FEATURES_CHILD_REPORT is set by the parent test");
    let running = serving(&url).boot().await.unwrap();
    let features = running.app().features().unwrap();
    let first = format!("{}\n", line(&decisions(&features).await));
    publish(&report, &first);
    until_async("the parent's override to be reloaded", async || {
        features.is_active("dark", "user:parent").await.unwrap()
    })
    .await;
    publish(&report, &format!("{first}{CONVERGED}\n"));
    std::future::pending::<()>().await;
}

/// 先写临时文件再改名，父进程不会读到写了一半的行。
fn publish(report: &str, content: &str) {
    let staged = format!("{report}.tmp");
    std::fs::write(&staged, content).unwrap();
    std::fs::rename(staged, report).unwrap();
}

fn spawn(url: &str, report: &Path) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "processes::judge_entry",
            "--ignored",
            "--nocapture",
        ])
        .env(DATABASE, url)
        .env(REPORT, report)
        .spawn()
        .unwrap()
}

fn reported(report: &Path) -> Vec<String> {
    std::fs::read_to_string(report)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_process_reaches_the_same_conclusions() {
    let db = sqlite();
    let dir = tempfile::tempdir().unwrap();
    let report = dir.path().join("decisions.txt");
    let mut running = serving(&db.url).boot().await.unwrap();
    let features = running.app().features().unwrap();
    let mut child = spawn(&db.url, &report);

    until_async("the child to report its decisions", async || {
        !reported(&report).is_empty()
    })
    .await;
    assert_eq!(reported(&report)[0], line(&decisions(&features).await));
    features.enable("dark", Some("user:parent")).await.unwrap();
    until_async("the child to reload the override", async || {
        reported(&report)
            .get(1)
            .is_some_and(|last| last == CONVERGED)
    })
    .await;
    child.kill().unwrap();
    child.wait().unwrap();
    drop(features);
    running.shutdown().await.unwrap();
}
