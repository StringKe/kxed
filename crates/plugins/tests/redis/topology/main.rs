//! 真实 Redis Cluster 与 Sentinel 拓扑用例，拓扑由仓库根 `compose.yaml` 的 `redis-cluster`、`redis-sentinel` profile 提供。

mod cluster;
#[cfg(feature = "redis-sentinel")]
mod sentinel;

use kxed_core::plugin::PluginManager;
use kxed_core::ConfigLoader;
use kxed_plugins::redis::fred::prelude::{
    Builder, Client, ClientLike, Config, Error, FromValue, KeysInterface, ReconnectPolicy,
    ServerConfig,
};
use kxed_plugins::redis::fred::types::{ClusterHash, CustomCommand, InfoKind};
use kxed_plugins::redis::{RedisPlugin, RedisPool};
use std::future::Future;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::time::{sleep, timeout};

const RECOVERY_LIMIT: Duration = Duration::from_secs(60);

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is required; run `cargo xtask services rounds --only redis-cluster` or `--only redis-sentinel`"))
}

/// 经 plugin 启动的 pool；health 每秒探测一次，故障转移后 readiness 的恢复不必等默认的 30s。
async fn boot(url: String) -> (PluginManager, RedisPool) {
    let repository = ConfigLoader::testing()
        .with_override("redis.url", url)
        .unwrap()
        .with_override("redis.health_check_interval", "1s")
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(RedisPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    assert!(manager.readiness().is_ready());
    let pool = manager.app_state().require::<RedisPool>().unwrap();
    (manager, pool.as_ref().clone())
}

/// 同一进程里的用例并发取 key；macOS 的系统时钟只到微秒，单靠时间戳会重名。
fn unique(tag: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    format!(
        "kxed:test:redis-topology:{tag}:{}:{nanos}:{next}",
        std::process::id()
    )
}

fn password(url: &str) -> Option<String> {
    Config::from_url(url).unwrap().password
}

/// 直连单个节点的 standalone client，用来读节点角色、执行 CLUSTER 与 SENTINEL 管理命令；刚 `docker start` 的节点要重试到能连上。
/// docker 的端口代理在节点就绪前就接受连接再关闭，所以首连交给重连策略，init 仍报错时换一个新 client 重来。
async fn node(port: u16, password: Option<String>) -> Client {
    let started = Instant::now();
    loop {
        let config = Config {
            server: ServerConfig::new_centralized("127.0.0.1", port),
            password: password.clone(),
            fail_fast: false,
            ..Config::default()
        };
        let client = Builder::from_config(config)
            .set_policy(ReconnectPolicy::new_constant(0, 100))
            .build()
            .unwrap();
        let remaining = RECOVERY_LIMIT.saturating_sub(started.elapsed());
        let error = match timeout(remaining, client.init()).await {
            Ok(Ok(_)) => return client,
            Ok(Err(error)) => error.to_string(),
            Err(_) => "init timed out".to_owned(),
        };
        let _ = client.quit().await;
        if started.elapsed() >= RECOVERY_LIMIT {
            panic!(
                "127.0.0.1:{port} did not accept a connection within {RECOVERY_LIMIT:?}: {error}"
            );
        }
        sleep(Duration::from_millis(100)).await;
    }
}

async fn command<R: FromValue>(
    client: &Client,
    name: &'static str,
    args: Vec<String>,
) -> Result<R, Error> {
    client
        .custom(
            CustomCommand::new_static(name, ClusterHash::Random, false),
            args,
        )
        .await
}

async fn replication(client: &Client) -> Result<String, String> {
    client
        .info(Some(InfoKind::Replication))
        .await
        .map_err(|error| error.to_string())
}

fn docker(args: &[&str]) {
    let status = Command::new("docker")
        .args(args)
        .stdout(Stdio::null())
        .status()
        .expect("docker CLI must be on PATH");
    assert!(status.success(), "docker {args:?} failed: {status}");
}

/// 反复执行 `attempt` 直到成功，超过 `RECOVERY_LIMIT` 时带最后一次的原因 panic。
async fn until<T, F, Fut>(what: &str, mut attempt: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, String>>,
{
    let started = Instant::now();
    loop {
        match attempt().await {
            Ok(value) => return value,
            Err(reason) if started.elapsed() > RECOVERY_LIMIT => {
                panic!("{what} did not happen within {RECOVERY_LIMIT:?}: {reason}")
            }
            Err(_) => sleep(Duration::from_millis(50)).await,
        }
    }
}

/// 从 `started` 起到经 pool 的 SET 加 GET 回读首次成功的耗时，即客户端视角的恢复时间。
async fn recover_writes(pool: &RedisPool, key: &str, started: Instant) -> Duration {
    until("pool writes after failover", || async {
        let value = format!("{:?}", started.elapsed());
        pool.set::<(), _, _>(key, value.as_str(), None, None, false)
            .await
            .map_err(|error| error.to_string())?;
        let read: Option<String> = pool.get(key).await.map_err(|error| error.to_string())?;
        if read.as_deref() == Some(value.as_str()) {
            Ok(())
        } else {
            Err(format!("read back {read:?}"))
        }
    })
    .await;
    started.elapsed()
}

async fn ready_again(manager: &PluginManager) {
    until("plugin readiness after failover", || async {
        if manager.readiness().is_ready() {
            Ok(())
        } else {
            Err("plugin is not ready".to_owned())
        }
    })
    .await;
}
