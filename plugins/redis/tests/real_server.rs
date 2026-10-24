use kxed_core::plugin::PluginManager;
use kxed_core::testing::{geometric_midpoint, EVENT_LIMIT};
use kxed_core::ConfigLoader;
use kxed_plugin_redis::fred::prelude::{
    Client, ClientLike, Expiration, KeysInterface, ListInterface,
};
use kxed_plugin_redis::fred::types::{ClusterHash, CustomCommand};
use kxed_plugin_redis::{RedisPlugin, RedisPool};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 与下面写进配置的 `redis.command_timeout` 一致：unresponsive 检查在这个量级内断开收不到回复的连接。
const COMMAND_TIMEOUT: Duration = Duration::from_millis(300);
const SERVER_PORT: &str = "6379";

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        panic!("{name} is required; run `cargo xtask services rounds --sql pg --only redis`")
    })
}

async fn booted() -> PluginManager {
    booted_with(&env("KXED_TEST_REDIS_URL"), &[]).await
}

async fn booted_with(url: &str, overrides: &[(&str, &str)]) -> PluginManager {
    let mut loader = ConfigLoader::testing()
        .with_override("redis.url", url)
        .unwrap();
    for (path, value) in overrides {
        loader = loader.with_override(path, *value).unwrap();
    }
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(loader.load().unwrap())
        .unwrap();
    manager.register(RedisPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    assert!(manager.readiness().is_ready());
    manager
}

/// 同一进程里的用例并发取 key；macOS 的系统时钟只到微秒，单靠时间戳会重名。
fn unique_key(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    format!(
        "kxed:test:redis-plugin:{label}:{}:{nanos}:{next}",
        std::process::id()
    )
}

#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_URL from `cargo xtask services env`"]
async fn a_real_server_serves_commands_through_the_plugin_pool() {
    let mut manager = booted().await;
    let pool = manager.app_state().require::<RedisPool>().unwrap();
    let key = unique_key("value");
    pool.set::<(), _, _>(&key, "value", Some(Expiration::EX(60)), None, false)
        .await
        .unwrap();
    let read: Option<String> = pool.get(&key).await.unwrap();
    assert_eq!(read.as_deref(), Some("value"));
    let deleted: i64 = pool.del(&key).await.unwrap();
    assert_eq!(deleted, 1);
    let gone: Option<String> = pool.get(&key).await.unwrap();
    assert_eq!(gone, None);

    manager.shutdown().await.unwrap();
}

/// 没有订阅的连接上，回复数组的首元素恰好是 `message`、`subscribe` 等 pubsub 前缀时也是普通回复：
/// 按 pubsub 帧吞掉它会让队首命令拿到下一条命令的回复，这条连接此后的回复全部错位。
#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_URL from `cargo xtask services env`"]
async fn list_values_shaped_like_pubsub_frames_keep_replies_paired() {
    let mut manager = booted().await;
    let pool = manager.app_state().require::<RedisPool>().unwrap();
    let client = pool.clients()[0].clone();
    let marker = unique_key("marker");
    client
        .set::<(), _, _>(&marker, "marker", Some(Expiration::EX(60)), None, false)
        .await
        .unwrap();
    for shape in [
        &["message", "news", "hello"][..],
        &["pmessage", "n*", "news", "hello"],
        &["smessage", "news", "hello"],
        &["subscribe", "news", "1"],
        &["unsubscribe", "news", "0"],
    ] {
        let key = unique_key(shape[0]);
        let _: i64 = client.rpush(&key, shape.to_vec()).await.unwrap();
        let _: bool = client.expire(&key, 60, None).await.unwrap();
        let listed = tokio::time::timeout(
            kxed_core::testing::EVENT_LIMIT,
            client.lrange::<Vec<String>, _>(&key, 0, -1),
        );
        let marked = tokio::time::timeout(
            kxed_core::testing::EVENT_LIMIT,
            client.get::<Option<String>, _>(&marker),
        );
        let (listed, marked) = tokio::join!(listed, marked);
        assert_eq!(
            listed.expect("LRANGE reply was swallowed").unwrap(),
            shape,
            "{shape:?}"
        );
        assert_eq!(
            marked.expect("GET reply never arrived").unwrap().as_deref(),
            Some("marker"),
            "{shape:?}"
        );
        let _: i64 = client.del(&key).await.unwrap();
    }
    let _: i64 = client.del(&marker).await.unwrap();
    manager.shutdown().await.unwrap();
}

/// 辅助容器共享专用容器的网络命名空间，持 NET_ADMIN 丢弃服务端口的入站包：连接不报错，也收不到回包。
struct Blackhole<'a> {
    container: &'a str,
    image: &'a str,
}

impl<'a> Blackhole<'a> {
    fn new(container: &'a str, image: &'a str) -> Self {
        iptables(container, image, "-I");
        Self { container, image }
    }
}

impl Drop for Blackhole<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let _ = iptables_command(self.container, self.image, "-D").status();
        } else {
            iptables(self.container, self.image, "-D");
        }
    }
}

fn iptables_command(container: &str, image: &str, action: &str) -> Command {
    let mut command = Command::new("docker");
    command
        .args(["run", "--rm", "--pull", "never", "--cap-add", "NET_ADMIN"])
        .args(["--network", &format!("container:{container}"), image])
        .args(["iptables", action, "INPUT", "!", "-i", "lo", "-p", "tcp"])
        .args(["--dport", SERVER_PORT, "-j", "DROP"]);
    command
}

fn iptables(container: &str, image: &str, action: &str) {
    let status = iptables_command(container, image, action).status().unwrap();
    assert!(
        status.success(),
        "iptables {action} in {container} failed: {status}"
    );
}

/// 服务端给每条连接分配的 id；连接换掉后 id 一定不同。
async fn connection_id(client: &Client) -> i64 {
    let command = CustomCommand::new_static("CLIENT", ClusterHash::Random, false);
    client.custom(command, vec!["ID"]).await.unwrap()
}

async fn until(what: &str, mut ready: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !ready().await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} did not happen within EVENT_LIMIT"));
}

/// 真实服务端前丢包时：命令在 `command_timeout` 量级内返回错误，unresponsive 检查断开全部业务连接，plugin readiness 转红；
/// 规则解除后同一个 plugin 不重启即恢复 ready，命令落在服务端新分配的连接上，证明旧连接是被换掉而不是等回包恢复。
/// 再次丢包后立即停机：QUIT 排在收不到回复的命令之后，shutdown 关闭连接即完成，不报超时。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs KXED_TEST_TASK_REDIS_URL, KXED_TEST_TASK_REDIS_CONTAINER and KXED_TEST_NETFILTER_IMAGE from `cargo xtask services rounds --only redis`"]
async fn blackholed_connections_to_a_real_server_are_replaced_and_readiness_recovers() {
    let container = env("KXED_TEST_TASK_REDIS_CONTAINER");
    let image = env("KXED_TEST_NETFILTER_IMAGE");
    let mut manager = booted_with(
        &env("KXED_TEST_TASK_REDIS_URL"),
        &[
            ("redis.pool_size", "2"),
            ("redis.health_check_interval", "1s"),
            ("redis.health_check_timeout", "300ms"),
            ("redis.health_check_failure_threshold", "1"),
            ("redis.command_timeout", "300ms"),
            ("redis.reconnect_initial_backoff", "1ms"),
            ("redis.reconnect_max_backoff", "50ms"),
        ],
    )
    .await;
    let pool = manager.app_state().require::<RedisPool>().unwrap();
    let mut before = Vec::new();
    for client in pool.clients() {
        before.push(connection_id(client).await);
    }

    {
        let _blackhole = Blackhole::new(&container, &image);
        let bound = geometric_midpoint(COMMAND_TIMEOUT, EVENT_LIMIT);
        for client in pool.clients() {
            let sent = Instant::now();
            assert!(client.ping::<String>(None).await.is_err());
            assert!(sent.elapsed() < bound, "{:?}", sent.elapsed());
        }
        until(
            "unresponsive detection to drop every pool connection",
            async || pool.clients().iter().all(|client| !client.is_connected()),
        )
        .await;
        until("the blackholed probe to degrade readiness", async || {
            !manager.readiness().is_every_plugin_ready()
        })
        .await;
    }

    until("readiness to recover without a restart", async || {
        manager.readiness().is_every_plugin_ready()
    })
    .await;
    for client in pool.clients() {
        until("commands to succeed on a fresh connection", async || {
            client.ping::<String>(None).await.is_ok()
        })
        .await;
        let id = connection_id(client).await;
        assert!(
            !before.contains(&id),
            "connection {id} survived the blackhole: {before:?}"
        );
    }
    assert!(manager.readiness().failures().is_empty());

    let _blackhole = Blackhole::new(&container, &image);
    let in_flight = pool
        .clients()
        .iter()
        .cloned()
        .map(|client| tokio::spawn(async move { client.ping::<String>(None).await }))
        .collect::<Vec<_>>();
    manager.shutdown().await.unwrap();
    for call in in_flight {
        assert!(call.await.unwrap().is_err());
    }
}
