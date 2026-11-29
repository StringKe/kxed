//! 直连单个节点读角色、发 CLUSTER 命令，按容器名 kill 与重启节点；写法与 `kxed-plugins::redis` 的拓扑用例一致。

use kxed_core::testing::EVENT_LIMIT;
use kxed_plugins::redis::fred::prelude::{
    Builder, Client, ClientLike, Config, Error, FromValue, ReconnectPolicy, ServerConfig,
};
use kxed_plugins::redis::fred::types::{ClusterHash, CustomCommand, InfoKind};
use std::future::Future;
use std::process::{Command, Stdio};
use std::time::Duration;
use tokio::time::{sleep, timeout};

/// 与 `compose.yaml` 的 `redis-cluster` profile 一致：六个节点，3 主 3 从。
pub const PORTS: [u16; 6] = [25391, 25392, 25393, 25394, 25395, 25396];
/// 刚 `docker start` 的节点在就绪前会接受连接再关闭，单次 init 卡住时换一个新 client 重来。
const CONNECT_ATTEMPT: Duration = Duration::from_secs(5);

pub fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        panic!(
            "{name} is required; run `cargo xtask services rounds --sql pg --only redis-cluster`"
        )
    })
}

pub fn password(url: &str) -> Option<String> {
    Config::from_url(url).unwrap().password
}

/// 反复执行 `attempt` 直到成功，超过 `EVENT_LIMIT` 时带最后一次的原因 panic。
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

/// 当前的主节点，每个都直连；节点只回答自己 slot 里的 key，其余回 `MOVED`。
pub async fn primaries(password: Option<String>) -> Vec<(u16, Client)> {
    let mut primaries = Vec::new();
    for port in PORTS {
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

/// 持有 `key` 的主节点端口：只有它对 `EXISTS` 回 1，其余主节点回 `MOVED`。
pub async fn owner(primaries: &[(u16, Client)], key: &str) -> u16 {
    for (port, client) in primaries {
        if let Ok(1) = command::<i64>(client, "EXISTS", vec![key.to_owned()]).await {
            return *port;
        }
    }
    panic!("no primary holds {key}");
}

/// 重启被 kill 的集群节点，等它作为副本重新加入、复制链路 up 且集群状态 ok，下一个用例拿到完整拓扑。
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
