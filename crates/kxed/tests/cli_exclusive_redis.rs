#![cfg(all(feature = "testing", feature = "cache-redis"))]
//! 命令单实例经共享 Redis 互斥：两个命令进程竞争同一把锁，持锁进程运行期间另一个以 69 退出，释放后再运行以 0 退出。
//! 子进程是本测试可执行文件按角色重跑本用例，`cargo xtask services rounds --kv <redis|valkey> --only cache` 运行。

use kxed::command::Record;
use kxed::config::ConfigLoader;
use kxed::plugins::cache::{AppCtxCache, CachePlugin};
use kxed::plugins::redis::RedisPlugin;
use kxed::prelude::*;
use kxed::testing::{EVENT_LIMIT, UNTESTED_LEASE};
use std::path::{Path, PathBuf};
use std::process::{Child, Command as Process, Output as ChildOutput, Stdio};
use std::time::Duration;

const ROLE: &str = "KXED_TEST_CLI_EXCLUSIVE_ROLE";
const READY: &str = "KXED_TEST_CLI_EXCLUSIVE_READY";
const RELEASE: &str = "KXED_TEST_CLI_EXCLUSIVE_RELEASE";
const PREFIX: &str = "KXED_TEST_CLI_EXCLUSIVE_PREFIX";
const TEST: &str = "a_second_process_exits_69_while_the_first_holds_the_redis_lock";
const LOCK_KEY: &str = "orders:reconcile";

/// 对账订单，同一时刻只跑一份；`holder` 角色持锁直到放行文件出现。
#[derive(Command)]
#[command(name = "orders reconcile")]
struct ReconcileOrders;

impl Command for ReconcileOrders {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let held = ctx
            .cache()?
            .run_exclusive(LOCK_KEY, UNTESTED_LEASE, || async {
                if std::env::var(ROLE).is_ok_and(|role| role == "holder") {
                    std::fs::write(env_path(READY), "held").expect("write the ready file");
                    let release = env_path(RELEASE);
                    tokio::time::timeout(EVENT_LIMIT, async {
                        while !release.exists() {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    })
                    .await
                    .expect("the parent releases the holder");
                }
                Ok::<_, AppErr>(())
            })
            .await?;
        if held.is_none() {
            return Err(
                AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "already running")
                    .with_code("orders_reconcile_busy"),
            );
        }
        Ok(Record::new().into())
    }
}

fn env_path(name: &str) -> PathBuf {
    PathBuf::from(std::env::var(name).unwrap_or_else(|_| panic!("{name} is set for the child")))
}

async fn child() -> ! {
    let url = std::env::var("KXED_TEST_CACHE_REDIS_URL")
        .expect("set KXED_TEST_CACHE_REDIS_URL to a dedicated Redis or Valkey");
    let prefix = std::env::var(PREFIX).expect("the parent passes the key prefix");
    let loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .and_then(|loader| loader.with_override("redis.url", url))
        .and_then(|loader| loader.with_override("cache.backend", "redis"))
        .and_then(|loader| loader.with_override("cache.redis.prefix", prefix))
        .expect("overrides");
    let outcome = App::new()
        .without_logging()
        .config(loader)
        .plugin(RedisPlugin::new())
        .plugin(CachePlugin::new())
        .call(["orders", "reconcile"])
        .await;
    eprint!("{}", outcome.stderr);
    std::process::exit(i32::from(outcome.code));
}

fn spawn(role: &str, prefix: &str, directory: &Path) -> Child {
    Process::new(std::env::current_exe().expect("test executable"))
        .args([TEST, "--exact", "--nocapture", "--ignored"])
        .env(ROLE, role)
        .env(PREFIX, prefix)
        .env(READY, directory.join("ready"))
        .env(RELEASE, directory.join("release"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the child process")
}

fn run(role: &str, prefix: &str, directory: &Path) -> ChildOutput {
    spawn(role, prefix, directory)
        .wait_with_output()
        .expect("child output")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn a_second_process_exits_69_while_the_first_holds_the_redis_lock() {
    if std::env::var(ROLE).is_ok() {
        child().await;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let prefix = format!("test-cli-exclusive-{}", std::process::id());
    let mut holder = spawn("holder", &prefix, directory.path());
    let ready = directory.path().join("ready");
    tokio::time::timeout(EVENT_LIMIT, async {
        while !ready.exists() {
            assert!(
                holder.try_wait().expect("poll the holder").is_none(),
                "the holder exited before taking the lock"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the holder takes the lock");

    let busy = run("second", &prefix, directory.path());
    let stderr = String::from_utf8_lossy(&busy.stderr);
    assert_eq!(busy.status.code(), Some(69), "{stderr}");
    assert!(stderr.contains("already running"), "{stderr}");

    std::fs::write(directory.path().join("release"), "go").expect("release the holder");
    let held = holder.wait_with_output().expect("holder output");
    assert_eq!(
        held.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&held.stderr)
    );

    let again = run("second", &prefix, directory.path());
    assert_eq!(
        again.status.code(),
        Some(0),
        "the lock was released: {}",
        String::from_utf8_lossy(&again.stderr)
    );
}
