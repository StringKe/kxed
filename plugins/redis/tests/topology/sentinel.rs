use super::{
    boot, command, docker, env, node, ready_again, recover_writes, replication, unique, until,
};
use kxed_plugin_redis::fred::prelude::{Client, ClientLike, Config, KeysInterface, ServerConfig};
use std::time::Instant;

const URL: &str = "KXED_TEST_REDIS_SENTINEL_URL";
const CONTAINER_PREFIX: &str = "KXED_TEST_REDIS_SENTINEL_CONTAINER_PREFIX";

struct Sentinel {
    client: Client,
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
        Self {
            client: node(hosts[0].port, password).await,
            service: service_name.to_string(),
        }
    }

    async fn master_port(&self) -> u16 {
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
    async fn promoted(&self, old: u16) -> u16 {
        until("sentinel reporting the promoted replica", || async {
            match self.master_port().await {
                port if port != old => Ok(port),
                port => Err(format!("sentinel still reports 127.0.0.1:{port}")),
            }
        })
        .await
    }

    /// 只有看到副本和全部三个 sentinel 后，客观下线投票与故障转移才可能发生。
    async fn settled(&self) {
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
    sentinel.client.quit().await.unwrap();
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
    sentinel.promoted(master).await;
    ready_again(&manager).await;

    docker(&["start", &container]);
    let restarted = node(master, secret).await;
    until("the old master rejoining as a replica", || async {
        let info = replication(&restarted).await?;
        if info.contains("role:slave") && info.contains("master_link_status:up") {
            Ok(())
        } else {
            Err(info)
        }
    })
    .await;
    sentinel.settled().await;
    let deleted: i64 = pool.del(key.as_str()).await.unwrap();
    assert_eq!(deleted, 1);
    restarted.quit().await.unwrap();
    sentinel.client.quit().await.unwrap();
    manager.shutdown().await.unwrap();
}
