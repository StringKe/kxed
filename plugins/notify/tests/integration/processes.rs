//! 真实多进程的投递合同：三个服务进程的 relay 共用一个 SQLite 文件库，父进程持续发通知，
//! 期间 SIGKILL 一个子进程、SIGSTOP 另一个超过租约再恢复。排空后每条通知至少推送一次，没有死信。

use crate::support::{manual, seaorm, sqlite, until_async, FakePush, Paid};
use kxed_core::plugin::AppState;
use kxed_core::push_spi::{InstalledUserPush, UserNotice, UserPush, UserPushFuture};
use kxed_core::testing::PluginHarness;
use kxed_core::Uid;
use kxed_plugin_notify::{NotifyPlugin, NotifyStore, Recipient};
use std::collections::HashSet;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::{Duration, Instant};

const DATABASE: &str = "KXED_TEST_NOTIFY_CHILD_DATABASE_URL";
const LOG: &str = "KXED_TEST_NOTIFY_CHILD_LOG";
const LEASE: Duration = Duration::from_secs(1);
const PUSH_COST: Duration = Duration::from_millis(5);

/// 每次推送向共享日志追加一行通知 id；一行一次 `write`，`O_APPEND` 下多进程不交错。
struct FileLog(PathBuf);

impl UserPush for FileLog {
    fn push(&self, _state: &AppState, _uid: Uid, notice: UserNotice) -> UserPushFuture {
        let path = self.0.clone();
        Box::pin(async move {
            tokio::time::sleep(PUSH_COST).await;
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(path)
                .unwrap();
            file.write_all(format!("{}\n", notice.id).as_bytes())
                .unwrap();
            Ok(true)
        })
    }
}

/// 父进程以 `--exact processes::relay_entry` 重新执行本测试二进制；单独运行时缺变量即失败。
#[tokio::test]
#[ignore = "child process entry of relays_survive_kill_and_stop"]
async fn relay_entry() {
    let url = std::env::var(DATABASE)
        .expect("KXED_TEST_NOTIFY_CHILD_DATABASE_URL is set by relays_survive_kill_and_stop");
    let log = std::env::var(LOG)
        .expect("KXED_TEST_NOTIFY_CHILD_LOG is set by relays_survive_kill_and_stop");
    let _running = PluginHarness::new()
        .config_override("database.url", url.as_str())
        .config_override("notify.lease_duration", "1s")
        .config_override("notify.batch_size", "8")
        .config_override("notify.poll_interval", "20ms")
        .config_override("notify.max_backoff", "100ms")
        .state(InstalledUserPush::new(Arc::new(FileLog(log.into()))))
        .plugin(seaorm())
        .plugin(NotifyPlugin::new())
        .boot()
        .await
        .unwrap();
    std::future::pending::<()>().await;
}

fn spawn(url: &str, log: &std::path::Path) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "processes::relay_entry",
            "--ignored",
            "--nocapture",
        ])
        .env(DATABASE, url)
        .env(LOG, log)
        .spawn()
        .unwrap()
}

fn signal(child: &Child, name: &str) {
    let status = Command::new("kill")
        .args([name, &child.id().to_string()])
        .status()
        .unwrap();
    assert!(status.success(), "kill {name}");
}

fn logged(log: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn relays_survive_kill_and_stop() {
    let db = sqlite();
    let log = tempfile::tempdir().unwrap();
    let log = log.path().join("pushed.log");
    let mut running = manual(&db.url, &FakePush::new()).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let mut children: Vec<Child> = (0..3).map(|_| spawn(&db.url, &log)).collect();
    let to = Recipient::user("42");
    let mut sent = HashSet::new();
    let started = Instant::now();
    let (mut killed, mut stopped, mut resumed) = (false, false, false);
    let mut invoice = 0;
    while started.elapsed() < LEASE * 7 {
        invoice += 1;
        sent.insert(store.notify(&to, Paid::push(invoice)).await.unwrap().id);
        tokio::time::sleep(PUSH_COST * 2).await;
        let elapsed = started.elapsed();
        if !killed && elapsed > LEASE {
            children[0].kill().unwrap();
            children[0].wait().unwrap();
            killed = true;
        }
        if !stopped && elapsed > LEASE * 2 {
            signal(&children[1], "-STOP");
            stopped = true;
        }
        if !resumed && elapsed > LEASE * 5 {
            signal(&children[1], "-CONT");
            resumed = true;
        }
    }

    until_async("the surviving relays to drain the outbox", async || {
        store
            .status()
            .await
            .unwrap()
            .iter()
            .all(|channel| channel.pending == 0)
    })
    .await;
    let status = store.status().await.unwrap();
    assert!(
        status.iter().all(|channel| channel.dead_letters == 0),
        "{status:?}"
    );
    let pushed: HashSet<String> = logged(&log).into_iter().collect();
    assert_eq!(
        pushed, sent,
        "every notification is pushed at least once and nothing else is"
    );
    for child in &mut children[1..] {
        child.kill().unwrap();
        child.wait().unwrap();
    }
    drop(store);
    running.shutdown().await.unwrap();
}
