use super::{
    RECOVERY_LIMIT, boot, command, docker, env, node, ready_again, recover_writes, replication,
    unique, until,
};
use kxed_plugins::redis::fred::prelude::{Client, ClientLike, Config, KeysInterface, ServerConfig};
use std::time::{Duration, Instant};
use tokio::time::{sleep, timeout};

const URL: &str = "KXED_TEST_REDIS_SENTINEL_URL";
const CONTAINER_PREFIX: &str = "KXED_TEST_REDIS_SENTINEL_CONTAINER_PREFIX";

/// 连着全部三个 sentinel：故障转移后各自的配置靠 hello 广播收敛，只问一个会漏掉还认旧主节点的那个。
struct Sentinel {
    clients: Vec<Client>,
    service: String,
}

impl Sentinel {
    async fn connect(url: &str) -> Self {
        let ServerConfig::Sentinel {
            hosts,
            service_name,
            password,
            ..
        } = Config::from_url(url).unwrap().server
        else {
            panic!("{URL} must use a -sentinel scheme");
        };
        let mut clients = Vec::new();
        for host in &hosts {
            clients.push(node(host.port, password.clone()).await);
        }
        Self {
            clients,
            service: service_name.to_string(),
        }
    }

    async fn reported(&self, sentinel: &Client) -> Result<u16, String> {
        let address: Vec<String> = command(
            sentinel,
            "SENTINEL",
            vec!["GET-MASTER-ADDR-BY-NAME".into(), self.service.clone()],
        )
        .await
        .map_err(|error| error.to_string())?;
        address[1].parse().map_err(|_| format!("{address:?}"))
    }

    /// 等三个 sentinel 都报告同一个新主节点：还认旧主节点的 sentinel 会在旧主节点重启后把新主节点改配回它的副本。
    async fn promoted(&self, old: u16) {
        until("every sentinel reporting the promoted replica", || async {
            match self.agreed().await? {
                port if port != old => Ok(()),
                port => Err(format!("sentinels still report {port}")),
            }
        })
        .await;
    }

    async fn agreed(&self) -> Result<u16, String> {
        let mut ports = Vec::new();
        for sentinel in &self.clients {
            ports.push(self.reported(sentinel).await?);
        }
        match ports.first() {
            Some(&port) if ports.iter().all(|other| *other == port) => Ok(port),
            _ => Err(format!("sentinels report {ports:?}")),
        }
    }

    /// 等待全部三个 Sentinel 均发现副本与同伴并认同同一主节点后返回主节点端口。
    async fn settled(&self) -> u16 {
        until(
            "every sentinel agreeing on the master and discovering the replica and its peers",
            || async {
                for sentinel in &self.clients {
                    let info: String = command(sentinel, "INFO", vec!["sentinel".into()])
                        .await
                        .map_err(|error| error.to_string())?;
                    let settled = info.contains(&format!("name={},status=ok", self.service))
                        && info.contains("slaves=1,sentinels=3");
                    if !settled {
                        return Err(info);
                    }
                }
                self.agreed().await
            },
        )
        .await
    }

    /// 三个 sentinel 各自的 `SENTINEL MASTER` 与 `INFO sentinel`，旧主节点迟迟不降级时随 panic 带出。
    async fn diagnostics(&self) -> String {
        let mut report = String::new();
        for sentinel in &self.clients {
            let master: Result<Vec<String>, _> = command(
                sentinel,
                "SENTINEL",
                vec!["MASTER".into(), self.service.clone()],
            )
            .await;
            let info: Result<String, _> = command(sentinel, "INFO", vec!["sentinel".into()]).await;
            report.push_str(&format!("{}: {master:?}\n{info:?}\n", sentinel.id()));
        }
        report
    }

    /// 等重启的旧主节点重新加入拓扑，期限是独立的 `RECOVERY_LIMIT`：通常 sentinel 把它改配为新主节点的副本（`+convert-to-slave`）；负载高时新主节点可能停顿超过 `down-after-milliseconds`，sentinel 把旧主节点重新选为主节点，这同样算恢复。
    async fn converged(&self, restarted: &Client, port: u16) {
        let mut last = String::new();
        let converted = timeout(RECOVERY_LIMIT, async {
            loop {
                match (self.agreed().await, replication(restarted).await) {
                    (Ok(master), Ok(info)) if Self::rejoined(&info, port, master) => return,
                    (Ok(master), Ok(info)) => last = format!("sentinels agree on {master}\n{info}"),
                    (Err(error), _) | (_, Err(error)) => last = error,
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        if converted.is_err() {
            let report = self.diagnostics().await;
            panic!(
                "127.0.0.1:{port} did not rejoin the topology within RECOVERY_LIMIT:\n{last}\n{report}"
            );
        }
    }

    /// 被重启的节点要么是 sentinel 认同的主节点的在线副本，要么自己就是那个主节点并带着一个在线副本。
    fn rejoined(info: &str, port: u16, master: u16) -> bool {
        if master == port {
            return info.contains("role:master")
                && info.contains("connected_slaves:1")
                && info.contains("state=online");
        }
        info.contains("role:slave")
            && info.contains(&format!("master_port:{master}"))
            && info.contains("master_link_status:up")
    }

    async fn close(self) {
        for sentinel in self.clients {
            sentinel.quit().await.unwrap();
        }
    }
}

#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_SENTINEL_URL and the redis-sentinel compose profile"]
async fn the_pool_reaches_the_master_that_sentinel_reports() {
    let url = env(URL);
    let sentinel = Sentinel::connect(&url).await;
    let master = sentinel.settled().await;
    let (mut manager, pool) = boot(url).await;
    for client in pool.clients() {
        let info = replication(client).await.unwrap();
        assert!(info.contains("role:master"), "{info}");
        let port: Vec<String> = command(client, "CONFIG", vec!["GET".into(), "port".into()])
            .await
            .unwrap();
        assert_eq!(port[1], master.to_string());
    }

    let keys: Vec<String> = (0..16)
        .map(|index| unique(&format!("sentinel-{index}")))
        .collect();
    let pipeline = pool.next().pipeline();
    for (index, key) in keys.iter().enumerate() {
        pipeline
            .set::<(), _, _>(key.as_str(), index as i64, None, None, false)
            .await
            .unwrap();
    }
    let _: Vec<String> = pipeline.all().await.unwrap();
    let values: Vec<i64> = pool.mget(keys.clone()).await.unwrap();
    assert_eq!(values, (0..16).collect::<Vec<i64>>());
    let deleted: i64 = pool.del(keys).await.unwrap();
    assert_eq!(deleted, 16);
    sentinel.close().await;
    manager.shutdown().await.unwrap();
}

#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_SENTINEL_URL, KXED_TEST_REDIS_SENTINEL_CONTAINER_PREFIX and the redis-sentinel compose profile"]
async fn a_master_failover_recovers_pool_reads_and_writes() {
    let url = env(URL);
    let secret = Config::from_url(&url).unwrap().password;
    let sentinel = Sentinel::connect(&url).await;
    let master = sentinel.settled().await;
    let (mut manager, pool) = boot(url).await;
    let key = unique("failover");
    pool.set::<(), _, _>(key.as_str(), "before", None, None, false)
        .await
        .unwrap();
    let acknowledged: i64 = command(pool.next(), "WAIT", vec!["1".into(), "5000".into()])
        .await
        .unwrap();
    assert_eq!(
        acknowledged, 1,
        "the replica must hold the key before the master is killed"
    );

    let container = format!("{}{master}", env(CONTAINER_PREFIX));
    docker(&["kill", &container]);
    let started = Instant::now();
    let read_back = until("the replicated key after failover", || async {
        match pool.get::<Option<String>, _>(key.as_str()).await {
            Ok(Some(value)) if value == "before" => Ok(started.elapsed()),
            other => Err(format!("{other:?}")),
        }
    })
    .await;
    let recovered = recover_writes(&pool, &key, started).await;
    println!(
        "redis-sentinel master 127.0.0.1:{master} killed; pool read the replicated key after {read_back:?}, writes recovered after {recovered:?}"
    );
    sentinel.promoted(master).await;
    ready_again(&manager).await;

    docker(&["start", &container]);
    let restarted = node(master, secret).await;
    sentinel.converged(&restarted, master).await;
    sentinel.settled().await;
    // 旧主节点被重新选为主节点时，副本全量同步它的空数据集，先经 pool 重写一次再删除。
    recover_writes(&pool, &key, Instant::now()).await;
    let deleted: i64 = pool.del(key.as_str()).await.unwrap();
    assert_eq!(deleted, 1);
    restarted.quit().await.unwrap();
    sentinel.close().await;
    manager.shutdown().await.unwrap();
}
