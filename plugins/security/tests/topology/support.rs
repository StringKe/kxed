//! 直连单个节点读角色、发 CLUSTER 与 SENTINEL 管理命令，按容器名 kill 与重启节点；写法与 kxed-plugin-redis 的拓扑用例一致。

use kxed_core::testing::EVENT_LIMIT;
use kxed_plugin_redis::fred::prelude::{
    Builder, Client, ClientLike, ClusterInterface, Config, Error, FromValue, ReconnectPolicy,
    Server, ServerConfig,
};
use kxed_plugin_redis::fred::types::{ClusterHash, CustomCommand, InfoKind};
use kxed_plugin_redis::fred::util::redis_keyslot;
use kxed_plugin_redis::RedisPool;
use std::future::Future;
use std::process::{Command, Stdio};
use std::time::Duration;
use tokio::time::{sleep, timeout};

/// 刚 `docker start` 的节点在就绪前会接受连接再关闭，单次 init 卡住时换一个新 client 重来。
const CONNECT_ATTEMPT: Duration = Duration::from_secs(5);

pub fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is required; run `cargo xtask services rounds --sql pg --only redis-cluster` or `--only redis-sentinel`"))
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

/// 拓扑的节点共享 `<prefix>net` 容器的网络命名空间，端口经它发布：把它从 compose 网络断开，
/// 测试进程与整个拓扑分区，节点之间经回环照常复制与投票，不触发故障转移。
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

    /// 重连后端口转发约一秒后才接受新连接；等每个发布端口都能 PING，下一个用例新建的连接才不会被拒。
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

/// 集群 client 缓存的 slot 表里拥有 `key` 的主节点。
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

pub struct Sentinel {
    client: Client,
    service: String,
    password: Option<String>,
}

impl Sentinel {
    /// compose 里 sentinel 与数据节点用同一个密码，这里沿用 URL 的数据节点密码，不依赖 `sentinel-auth` feature 的字段。
    pub async fn connect(url: &str) -> Self {
        let config = Config::from_url(url).unwrap();
        let ServerConfig::Sentinel {
            hosts,
            service_name,
            ..
        } = config.server
        else {
            panic!("{url} must use a -sentinel scheme");
        };
        Self {
            client: node(hosts[0].port, config.password.clone()).await,
            service: service_name.to_string(),
            password: config.password,
        }
    }

    pub async fn master_port(&self) -> u16 {
        let address: Vec<String> = command(
            &self.client,
            "SENTINEL",
            vec!["GET-MASTER-ADDR-BY-NAME".into(), self.service.clone()],
        )
        .await
        .unwrap();
        address[1].parse().unwrap()
    }

    /// 没有主导故障转移的 sentinel 要等下一轮 hello 广播才更新主节点，业务恢复时它可能还报旧端口。
    pub async fn promoted(&self, old: u16) -> u16 {
        until("sentinel reporting the promoted replica", || async {
            match self.master_port().await {
                port if port != old => Ok(port),
                port => Err(format!("sentinel still reports 127.0.0.1:{port}")),
            }
        })
        .await
    }

    /// 只有看到副本和全部三个 sentinel 后，客观下线投票与故障转移才可能发生。
    pub async fn settled(&self) {
        until("sentinel discovering the replica and its peers", || async {
            let info: String = command(&self.client, "INFO", vec!["sentinel".into()])
                .await
                .map_err(|error| error.to_string())?;
            let settled = info.contains(&format!("name={},status=ok", self.service))
                && info.contains("slaves=1,sentinels=3");
            if settled {
                Ok(())
            } else {
                Err(info)
            }
        })
        .await;
    }

    /// 重启被 kill 的旧主节点，等它作为副本跟上新主节点、sentinel 重新看到完整拓扑。
    pub async fn rejoin(&self, container: &str, port: u16) {
        docker(&["start", container]);
        let restarted = node(port, self.password.clone()).await;
        until("the old master rejoining as a replica", || async {
            let info = replication(&restarted).await?;
            if info.contains("role:slave") && info.contains("master_link_status:up") {
                Ok(())
            } else {
                Err(info)
            }
        })
        .await;
        restarted.quit().await.unwrap();
        self.settled().await;
    }

    pub async fn close(self) {
        self.client.quit().await.unwrap();
    }
}
