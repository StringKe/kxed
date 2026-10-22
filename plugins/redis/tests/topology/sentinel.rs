use super::{
    boot, command, docker, env, node, ready_again, recover_writes, replication, unique, until,
    RECOVERY_LIMIT,
};
use kxed_plugin_redis::fred::prelude::{Client, ClientLike, Config, KeysInterface, ServerConfig};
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

    async fn master_port(&self) -> u16 {
        self.reported(&self.clients[0]).await.unwrap()
    }

    /// 等三个 sentinel 都报告同一个新主节点：还认旧主节点的 sentinel 会在旧主节点重启后把新主节点改配回它的副本。
    async fn promoted(&self, old: u16) -> u16 {
        until("every sentinel reporting the promoted replica", || async {
            let mut ports = Vec::new();
            for sentinel in &self.clients {
                ports.push(self.reported(sentinel).await?);
            }
            match ports.first() {
                Some(&port) if port != old && ports.iter().all(|other| *other == port) => Ok(port),
                _ => Err(format!("sentinels report {ports:?}")),
            }
        })
        .await
    }

    /// 只有看到副本和全部三个 sentinel 后，客观下线投票与故障转移才可能发生。
    async fn settled(&self) {
        until(
            "every sentinel discovering the replica and its peers",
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
                Ok(())
            },
        )
        .await;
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

    /// 等 sentinel 把重启的旧主节点改配为 `master` 的副本（`+convert-to-slave`）并跟上复制。
    async fn converted(&self, restarted: &Client, port: u16, master: u16) {
        let mut last = String::new();
        let converted = timeout(RECOVERY_LIMIT, async {
            loop {
                match replication(restarted).await {
                    Ok(info)
                        if info.contains("role:slave")
                            && info.contains(&format!("master_port:{master}"))
                            && info.contains("master_link_status:up") =>
                    {
                        return;
                    }
                    Ok(info) => last = info,
                    Err(error) => last = error,
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        if converted.is_err() {
            let report = self.diagnostics().await;
            panic!("127.0.0.1:{port} did not become a replica of 127.0.0.1:{master} within RECOVERY_LIMIT:\n{last}\n{report}");
        }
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
    let (mut manager, pool) = boot(url).await;
    let master = sentinel.master_port().await;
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
    sentinel.settled().await;
    let (mut manager, pool) = boot(url).await;
    let master = sentinel.master_port().await;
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
    println!("redis-sentinel master 127.0.0.1:{master} killed; pool read the replicated key after {read_back:?}, writes recovered after {recovered:?}");
    let promoted = sentinel.promoted(master).await;
    ready_again(&manager).await;

    docker(&["start", &container]);
    let restarted = node(master, secret).await;
    sentinel.converted(&restarted, master, promoted).await;
    sentinel.settled().await;
    let deleted: i64 = pool.del(key.as_str()).await.unwrap();
    assert_eq!(deleted, 1);
    restarted.quit().await.unwrap();
    sentinel.close().await;
    manager.shutdown().await.unwrap();
}
