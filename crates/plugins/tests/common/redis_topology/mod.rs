//! 共享的 Redis Cluster / Sentinel 拓扑测试夹具：直连单节点读取角色、执行管理命令、制造容器故障与网络分区。
#![allow(dead_code)]

mod sentinel;

#[allow(unused_imports)]
pub use sentinel::Sentinel;

use kxed_core::testing::EVENT_LIMIT;
use kxed_plugins::redis::fred::prelude::{
    Builder, Client, ClientLike, ClusterInterface, Config, Error, FromValue, ReconnectPolicy,
    Server, ServerConfig,
};
use kxed_plugins::redis::fred::types::{ClusterHash, CustomCommand, InfoKind};
use kxed_plugins::redis::fred::util::redis_keyslot;
use kxed_plugins::redis::RedisPool;
use std::future::Future;
use std::process::{Command, Stdio};
use std::time::Duration;
use tokio::time::{sleep, timeout};

/// 与 `compose.yaml` 的 `redis-cluster` profile 一致：六个节点，3 主 3 从。
pub const CLUSTER_PORTS: [u16; 6] = [25391, 25392, 25393, 25394, 25395, 25396];
/// 刚 `docker start` 的节点在就绪前可能先接受连接再关闭，单次 `init` 卡住时新建客户端重试。
const CONNECT_ATTEMPT: Duration = Duration::from_secs(5);

pub fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is required; run `cargo xtask services rounds --sql pg --only redis-cluster` or `--only redis-sentinel`"))
}

pub fn password(url: &str) -> Option<String> {
    Config::from_url(url).unwrap().password
}

/// 反复执行 `attempt` 直至成功，超过 `EVENT_LIMIT` 时附带末次原因 panic。
pub async fn until<T, F, Fut>(what: &str, mut attempt: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, String>>,
{
    let mut last = String::new();
    let settled = timeout(EVENT_LIMIT, async {
        loop {
            match attempt().await {
                Ok(value) => return value,
                Err(reason) => last = reason,
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    settled.unwrap_or_else(|_| panic!("{what} did not happen within EVENT_LIMIT: {last}"))
}

pub async fn node(port: u16, password: Option<String>) -> Client {
    until(&format!("127.0.0.1:{port} accepting a connection"), || {
        let password = password.clone();
        async move {
            let config = Config {
                server: ServerConfig::new_centralized("127.0.0.1", port),
                password,
                fail_fast: false,
                ..Config::default()
            };
            let client = Builder::from_config(config)
                .set_policy(ReconnectPolicy::new_constant(0, 100))
                .build()
                .map_err(|error| error.to_string())?;
            let reason = match timeout(CONNECT_ATTEMPT, client.init()).await {
                Ok(Ok(_)) => return Ok(client),
                Ok(Err(error)) => error.to_string(),
                Err(_) => "init timed out".to_owned(),
            };
            let _ = client.quit().await;
            Err(reason)
        }
    })
    .await
}

pub async fn command<R: FromValue>(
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

pub async fn replication(client: &Client) -> Result<String, String> {
    client
        .info(Some(InfoKind::Replication))
        .await
        .map_err(|error| error.to_string())
}

pub fn docker(args: &[&str]) {
    let status = Command::new("docker")
        .args(args)
        .stdout(Stdio::null())
        .status()
        .expect("docker CLI must be on PATH");
    assert!(status.success(), "docker {args:?} failed: {status}");
}

fn docker_output(args: &[&str]) -> String {
    let output = Command::new("docker")
        .args(args)
        .output()
        .expect("docker CLI must be on PATH");
    assert!(
        output.status.success(),
        "docker {args:?} failed: {output:?}"
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// 断开共享网络命名空间容器 `<prefix>net` 与 compose 网络，使测试进程与拓扑分区而不阻断节点间回环通信。
pub struct Partition {
    container: String,
    network: String,
    password: Option<String>,
    healed: bool,
}

impl Partition {
    pub fn start(prefix: &str, password: Option<String>) -> Self {
        let container = format!("{prefix}net");
        let network = docker_output(&[
            "inspect",
            "-f",
            "{{range $name, $_ := .NetworkSettings.Networks}}{{$name}}{{end}}",
            &container,
        ]);
        docker(&["network", "disconnect", &network, &container]);
        Self {
            container,
            network,
            password,
            healed: false,
        }
    }

    /// 重连网络并等待全部发布端口响应 `PING`。
    pub async fn heal(mut self) {
        docker(&["network", "connect", &self.network, &self.container]);
        self.healed = true;
        let published = docker_output(&["port", &self.container]);
        for line in published.lines() {
            let port = line.rsplit(':').next().unwrap().parse().unwrap();
            node(port, self.password.clone())
                .await
                .quit()
                .await
                .unwrap();
        }
    }
}

impl Drop for Partition {
    fn drop(&mut self) {
        if !self.healed {
            let _ = Command::new("docker")
                .args(["network", "connect", &self.network, &self.container])
                .status();
        }
    }
}

/// 读取集群客户端缓存的 slot 表中持有 `key` 的主节点。
pub fn owner(pool: &RedisPool, key: &str) -> Server {
    let routing = pool
        .next()
        .cached_cluster_state()
        .expect("a cluster client caches the slot map");
    routing
        .get_server(redis_keyslot(key.as_bytes()))
        .expect("every slot has an owner")
        .clone()
}

/// 直连当前全部集群主节点；节点只回答自己 slot 里的 key，其余返回 `MOVED`。
pub async fn primaries(password: Option<String>) -> Vec<(u16, Client)> {
    let mut primaries = Vec::new();
    for port in CLUSTER_PORTS {
        let client = node(port, password.clone()).await;
        if replication(&client).await.unwrap().contains("role:master") {
            primaries.push((port, client));
        } else {
            client.quit().await.unwrap();
        }
    }
    assert_eq!(primaries.len(), 3, "the cluster has three primaries");
    primaries
}

/// 探测持有 `key` 的主节点端口：只有它对 `EXISTS` 返回 1，其余主节点返回 `MOVED`。
pub async fn owner_port(primaries: &[(u16, Client)], key: &str) -> u16 {
    for (port, client) in primaries {
        if let Ok(1) = command::<i64>(client, "EXISTS", vec![key.to_owned()]).await {
            return *port;
        }
    }
    panic!("no primary holds {key}");
}

/// 重启停止的集群节点并等待其作为在线副本加入且集群状态恢复 `ok`。
pub async fn rejoin_cluster(container: &str, port: u16, password: Option<String>) {
    docker(&["start", container]);
    let restarted = node(port, password).await;
    until("the old primary rejoining as a replica", || async {
        let info = replication(&restarted).await?;
        let state: String = command(&restarted, "CLUSTER", vec!["INFO".into()])
            .await
            .map_err(|error| error.to_string())?;
        let joined = info.contains("role:slave")
            && info.contains("master_link_status:up")
            && state.contains("cluster_state:ok");
        if joined {
            Ok(())
        } else {
            Err(format!("{info}\n{state}"))
        }
    })
    .await;
    restarted.quit().await.unwrap();
}
