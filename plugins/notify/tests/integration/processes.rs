//! 真实多进程的投递合同：三个服务进程的 relay 共用一个数据库，父进程持续发通知，
//! 期间 SIGKILL 一个子进程、SIGSTOP 另一个超过租约再恢复。排空后每条通知至少推送一次，没有死信。
//! SQLite 文件库随 gate 运行，PostgreSQL、MySQL 与 TiDB 由 `shared_database_contract` 在 `notify` 轮次里运行。

use crate::support::{FakePush, Paid, manual, seaorm, sqlite, until_async};
use kxed_core::Uid;
use kxed_core::plugin::AppState;
use kxed_core::push_spi::{InstalledUserPush, UserNotice, UserPush, UserPushFuture};
use kxed_core::testing::PluginHarness;
use kxed_plugin_notify::{NotifyPlugin, NotifyStore};
use std::collections::HashSet;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const DATABASE: &str = "KXED_TEST_NOTIFY_CHILD_DATABASE_URL";
const LOG: &str = "KXED_TEST_NOTIFY_CHILD_LOG";
const LEASE: Duration = Duration::from_secs(1);
const PUSH_COST: Duration = Duration::from_millis(5);
const SLOW_WRITE: Duration = Duration::from_millis(500);
/// SQLite 的 `busy_timeout` 与连接池 `acquire_timeout` 都是 5s，一次写入最长等到这里就返回错误。
const WRITE_LIMIT: Duration = Duration::from_secs(8);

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

/// 用例中途失败时也要先 SIGCONT 再杀掉全部子进程，否则被冻结的 relay 一直占着共享库的连接。
struct Children(Vec<Child>);

impl Drop for Children {
    fn drop(&mut self) {
        for child in &mut self.0 {
            let _ = Command::new("kill")
                .args(["-CONT", &child.id().to_string()])
                .status();
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn signal(pid: u32, name: &str) {
    let status = Command::new("kill")
        .args([name, &pid.to_string()])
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
    relays_survive_kill_and_stop_on(&db.url).await;
}

/// SIGSTOP 与 SIGCONT 由独立任务按时发出：被冻结的 relay 若正持有写锁，父进程的写入会卡住，不能让 CONT 排在这次写入之后。
/// 冻结期间的写入要么成功，要么在 `WRITE_LIMIT` 内以 `Unavailable` 失败；冻结之外的写入必须成功。
pub(crate) async fn relays_survive_kill_and_stop_on(url: &str) {
    let log = tempfile::tempdir().unwrap();
    let log = log.path().join("pushed.log");
    let mut running = manual(url, &FakePush::new()).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let mut children = Children((0..3).map(|_| spawn(url, &log)).collect());
    let frozen = Arc::new(AtomicBool::new(false));
    let freezer = tokio::spawn({
        let (pid, frozen) = (children.0[1].id(), frozen.clone());
        async move {
            tokio::time::sleep(LEASE * 2).await;
            frozen.store(true, Ordering::SeqCst);
            signal(pid, "-STOP");
            tokio::time::sleep(LEASE * 3).await;
            signal(pid, "-CONT");
            frozen.store(false, Ordering::SeqCst);
        }
    });
    let to = crate::support::user("42");
    let mut sent = HashSet::new();
    let started = Instant::now();
    let mut killed = false;
    let mut invoice = 0;
    while started.elapsed() < LEASE * 7 {
        invoice += 1;
        let (begun, was_frozen) = (Instant::now(), frozen.load(Ordering::SeqCst));
        let written = store.notify(&to, Paid::push(invoice)).await;
        let took = begun.elapsed();
        if took > SLOW_WRITE {
            eprintln!(
                "write {invoice} took {took:?} at {:?} after start, frozen at begin {was_frozen}: {written:?}",
                begun.duration_since(started)
            );
        }
        assert!(took < WRITE_LIMIT, "write {invoice} took {took:?}");
        match written {
            Ok(sent_one) => {
                sent.insert(sent_one.id);
            }
            Err(error) => assert!(
                was_frozen || frozen.load(Ordering::SeqCst),
                "write {invoice} failed outside the freeze: {error:?}"
            ),
        }
        tokio::time::sleep(PUSH_COST * 2).await;
        if !killed && started.elapsed() > LEASE {
            children.0[0].kill().unwrap();
            children.0[0].wait().unwrap();
            killed = true;
        }
    }
    freezer.await.unwrap();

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
    drop(children);
    drop(store);
    running.shutdown().await.unwrap();
}
