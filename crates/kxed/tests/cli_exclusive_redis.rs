#![cfg(all(feature = "testing", feature = "cache-redis"))]
//! 命令单实例经共享 Redis 互斥：两个命令进程竞争同一把锁，持锁进程运行期间另一个以 69 退出，释放后再运行以 0 退出；
//! 持锁进程被 SIGKILL 后锁不会释放，要等 ttl 到期，之后下一次运行以 0 退出。
//! 子进程是本测试可执行文件按角色重跑 `TEST` 指向的用例，`cargo xtask services rounds --kv <redis|valkey> --only cache` 运行。

use kxed::command::Record;
use kxed::config::ConfigLoader;
use kxed::plugins::cache::{AppCtxCache, CachePlugin};
use kxed::plugins::redis::RedisPlugin;
use kxed::prelude::*;
use kxed::testing::{EVENT_LIMIT, STORAGE_SETTLE, UNTESTED_LEASE};
use std::path::{Path, PathBuf};
use std::process::{Child, Command as Process, Output as ChildOutput, Stdio};
use std::time::Duration;

const ROLE: &str = "KXED_TEST_CACHE_CHILD_ROLE";
const READY: &str = "KXED_TEST_CACHE_CHILD_READY";
const RELEASE: &str = "KXED_TEST_CACHE_CHILD_RELEASE";
const PREFIX: &str = "KXED_TEST_CACHE_CHILD_PREFIX";
const TTL_MS: &str = "KXED_TEST_CACHE_CHILD_TTL_MS";
const TEST: &str = "shared_redis_second_command_process_exits_69_while_the_first_holds_the_lock";
const LOCK_KEY: &str = "orders:reconcile";
/// 被杀的持锁进程留下的锁立即到期，用来观察到期之后下一次运行成功。
const EXPIRING_HOLDER_TTL: Duration = Duration::from_millis(1);

/// 对账订单，同一时刻只跑一份；`holder` 角色持锁直到放行文件出现。
#[derive(Command)]
#[command(name = "orders reconcile")]
struct ReconcileOrders;

impl Command for ReconcileOrders {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let ttl = std::env::var(TTL_MS)
            .ok()
            .and_then(|millis| millis.parse().ok())
            .map_or(UNTESTED_LEASE, Duration::from_millis);
        let held = ctx
            .cache()?
            .run_exclusive(LOCK_KEY, ttl, || async {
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

fn spawn(role: &str, prefix: &str, directory: &Path, ttl: Option<Duration>) -> Child {
    let mut process = Process::new(std::env::current_exe().expect("test executable"));
    process
        .args([TEST, "--exact", "--nocapture", "--ignored"])
        .env(ROLE, role)
        .env(PREFIX, prefix)
        .env(READY, directory.join("ready"))
        .env(RELEASE, directory.join("release"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(ttl) = ttl {
        process.env(TTL_MS, ttl.as_millis().to_string());
    }
    process.spawn().expect("spawn the child process")
}

/// 异步轮询子进程退出，外层的 `timeout` 因此能在子进程卡住时生效；超时时杀掉子进程再失败。
async fn run(role: &str, prefix: &str, directory: &Path) -> ChildOutput {
    let mut child = spawn(role, prefix, directory, None);
    let exited = tokio::time::timeout(EVENT_LIMIT, async {
        while child.try_wait().expect("poll the child").is_none() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    if exited.is_err() {
        child.kill().expect("SIGKILL the stuck child");
        panic!("the {role} command did not exit");
    }
    child.wait_with_output().expect("child output")
}

async fn killed_holder(prefix: &str, directory: &Path, ttl: Option<Duration>) {
    let mut holder = spawn("holder", prefix, directory, ttl);
    until_held(&mut holder, directory).await;
    holder.kill().expect("SIGKILL the holder");
    holder.wait().expect("reap the holder");
}

async fn until_held(holder: &mut Child, directory: &Path) {
    let ready = directory.join("ready");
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
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn shared_redis_a_killed_lock_holder_blocks_the_next_command_until_its_ttl() {
    // 租约是 UNTESTED_LEASE，本用例期间不会到期：69 只能来自被杀进程留下的锁。键留在本轮重建的专用容器里。
    let held = tempfile::tempdir().expect("tempdir");
    let prefix = format!("test-cli-exclusive-killed-{}", std::process::id());
    killed_holder(&prefix, held.path(), None).await;
    let busy = run("second", &prefix, held.path()).await;
    let stderr = String::from_utf8_lossy(&busy.stderr);
    assert_eq!(busy.status.code(), Some(69), "{stderr}");
    assert!(stderr.contains("already running"), "{stderr}");

    let expiring = tempfile::tempdir().expect("tempdir");
    let prefix = format!("test-cli-exclusive-expiring-{}", std::process::id());
    killed_holder(&prefix, expiring.path(), Some(EXPIRING_HOLDER_TTL)).await;
    tokio::time::timeout(STORAGE_SETTLE, async {
        while run("second", &prefix, expiring.path()).await.status.code() != Some(0) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("the killed holder's lock expires at its ttl");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn shared_redis_second_command_process_exits_69_while_the_first_holds_the_lock() {
    if std::env::var(ROLE).is_ok() {
        child().await;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let prefix = format!("test-cli-exclusive-{}", std::process::id());
    let mut holder = spawn("holder", &prefix, directory.path(), None);
    until_held(&mut holder, directory.path()).await;

    let busy = run("second", &prefix, directory.path()).await;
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

    let again = run("second", &prefix, directory.path()).await;
    assert_eq!(
        again.status.code(),
        Some(0),
        "the lock was released: {}",
        String::from_utf8_lossy(&again.stderr)
    );
}
