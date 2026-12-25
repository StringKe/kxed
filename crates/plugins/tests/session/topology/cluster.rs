use super::redis_topology::{
    command, docker, env, node, owner_port as owner, password, primaries, rejoin_cluster,
    replication, until,
};
use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::routing::get;
use http_body_util::BodyExt;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_plugins::redis::fred::prelude::{ClientLike, KeysInterface};
use kxed_plugins::redis::{RedisPlugin, RedisPool};
use kxed_plugins::session::tower_sessions::session::Id;
use kxed_plugins::session::{
    RedisSessionStore, Session, SessionBackend, SessionClass, SessionKey, SessionPlugin,
    SessionReader, StoredRecord,
};
use std::collections::BTreeMap;
use time::OffsetDateTime;
use tower::ServiceExt;

const URL: &str = "KXED_TEST_REDIS_CLUSTER_URL";
const CONTAINER_PREFIX: &str = "KXED_TEST_REDIS_CLUSTER_CONTAINER_PREFIX";

async fn counter(session: Session) -> String {
    let value = session.get::<u64>("counter").await.unwrap().unwrap_or(0);
    session.insert("counter", value + 1).await.unwrap();
    value.to_string()
}

async fn logout(session: Session) -> &'static str {
    session.flush().await.unwrap();
    "bye"
}

fn harness(url: &str) -> PluginHarness {
    PluginHarness::new()
        .config_override("redis.url", url)
        .config_override("redis.reconnect_initial_backoff", "10ms")
        .config_override("redis.reconnect_max_backoff", "50ms")
        .config_override("session.anonymous.ttl", "60s")
        .plugin(RedisPlugin::new())
        .config_override("session.backend", "redis")
        .plugin(SessionPlugin::new())
}

async fn app(url: &str) -> RunningPluginHarness {
    let routes = Router::new()
        .route("/", get(counter))
        .route("/logout", get(logout));
    harness(url).boot_http(routes, None).await.unwrap()
}

struct Visit {
    status: StatusCode,
    cookie: Option<String>,
    body: String,
}

async fn visit(running: &RunningPluginHarness, path: &str, cookie: &str) -> Visit {
    let mut builder = Request::builder().uri(path);
    if !cookie.is_empty() {
        builder = builder.header(COOKIE, cookie);
    }
    let response = running
        .http()
        .unwrap()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let cookie = response.headers().get(SET_COOKIE).map(|value| {
        let value = value.to_str().unwrap();
        value.split(';').next().unwrap().to_owned()
    });
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Visit {
        status,
        cookie,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

/// 第一次访问签发 session，返回 cookie 与它的记录 key；键格式为 `kxed:session:{<SessionKey>}`。
async fn fresh(running: &RunningPluginHarness) -> (String, Id, String) {
    let first = visit(running, "/", "").await;
    assert_eq!((first.status, first.body.as_str()), (StatusCode::OK, "0"));
    let cookie = first.cookie.expect("a new session sets its cookie");
    let id: Id = cookie.split_once('=').unwrap().1.parse().unwrap();
    let key = format!("kxed:session:{{{}}}", SessionKey::of(&id));
    (cookie, id, key)
}

async fn exists(pool: &RedisPool, key: &str) -> i64 {
    pool.exists(key).await.unwrap()
}

/// 记录按哈希槽分布于各主节点：正常读写、服务端到期换发新会话，以及 `Session::flush` 与 `SessionReader::delete` 主动撤销后均无法凭原 Cookie 读回状态。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL and the redis-cluster compose profile"]
async fn sessions_round_trip_expire_and_revoke_on_a_cluster() {
    let mut running = app(&env(URL)).await;
    let pool = running.state::<RedisPool>().unwrap();
    let reader = running.state::<SessionReader>().unwrap();

    let (cookie, _, key) = fresh(&running).await;
    assert_eq!(visit(&running, "/", &cookie).await.body, "1");
    let ttl: i64 = pool.ttl(key.as_str()).await.unwrap();
    assert!((1..=60).contains(&ttl), "anonymous ttl {ttl}");
    let _: i64 = pool.pexpire(key.as_str(), 1, None).await.unwrap();
    until("the expired record to leave the cluster", || async {
        match exists(&pool, &key).await {
            0 => Ok(()),
            _ => Err(key.clone()),
        }
    })
    .await;
    let expired = visit(&running, "/", &cookie).await;
    assert_eq!(
        (expired.status, expired.body.as_str()),
        (StatusCode::OK, "0")
    );
    assert!(
        expired
            .cookie
            .as_ref()
            .is_some_and(|renewed| *renewed != cookie)
    );

    let (cookie, _, key) = fresh(&running).await;
    assert_eq!(visit(&running, "/", &cookie).await.body, "1");
    assert_eq!(
        visit(&running, "/logout", &cookie).await.status,
        StatusCode::OK
    );
    assert_eq!(exists(&pool, &key).await, 0);
    let logged_out = visit(&running, "/", &cookie).await;
    assert_eq!(logged_out.body, "0");

    let (cookie, id, key) = fresh(&running).await;
    reader.delete(id).await.unwrap();
    assert_eq!(exists(&pool, &key).await, 0);
    let revoked = visit(&running, "/", &cookie).await;
    assert_eq!(revoked.body, "0");
    let leftovers = [expired.cookie, logged_out.cookie, revoked.cookie];
    for leftover in leftovers.into_iter().flatten() {
        let id: Id = leftover.split_once('=').unwrap().1.parse().unwrap();
        reader.delete(id).await.unwrap();
    }
    running.shutdown().await.unwrap();
}

/// `session stat` 的计数逐个主节点 SCAN：写入落在全部三个主节点上，计数的增量等于写入数，删除后回到原值。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL and the redis-cluster compose profile"]
async fn session_stat_counts_records_on_every_primary() {
    let url = env(URL);
    let mut running = harness(&url).boot().await.unwrap();
    let pool = running.state::<RedisPool>().unwrap();
    let reader = running.state::<SessionReader>().unwrap();
    assert_eq!(reader.backend(), "RedisSessionStore");
    let store = RedisSessionStore::new(pool.as_ref().clone());
    let record = StoredRecord {
        bytes: b"{}".to_vec(),
        expiry: OffsetDateTime::now_utc() + time::Duration::minutes(5),
        class: SessionClass::Anonymous,
    };
    let keys: Vec<SessionKey> = (0..60).map(|_| SessionKey::of(&Id::default())).collect();

    let before = reader.count().await.unwrap().unwrap();
    for key in &keys {
        assert!(store.create(*key, &record).await.unwrap());
    }
    let after = reader.count().await.unwrap().unwrap();
    assert_eq!(after - before, keys.len() as u64);

    let primaries = primaries(password(&url)).await;
    let mut per_primary = BTreeMap::new();
    for key in &keys {
        let port = owner(&primaries, &store.record_key(*key)).await;
        *per_primary.entry(port).or_insert(0_u32) += 1;
    }
    assert_eq!(per_primary.len(), 3, "{per_primary:?}");
    for key in &keys {
        store.delete(*key).await.unwrap();
    }
    assert_eq!(reader.count().await.unwrap().unwrap(), before);
    for (_, client) in primaries {
        client.quit().await.unwrap();
    }
    running.shutdown().await.unwrap();
}

/// 等 `key` 复制到持有它的主节点的副本：故障切换后读到的就是这份数据。
async fn replicated(primary: u16, key: &str, password: Option<String>) {
    let owner = node(primary, password.clone()).await;
    let info = replication(&owner).await.unwrap();
    let replica: u16 = info
        .lines()
        .find_map(|line| line.strip_prefix("slave0:"))
        .and_then(|line| {
            line.split(',')
                .find_map(|field| field.strip_prefix("port="))
        })
        .unwrap_or_else(|| panic!("127.0.0.1:{primary} has no replica: {info}"))
        .parse()
        .unwrap();
    let replica = node(replica, password).await;
    let _: String = command(&replica, "READONLY", Vec::new()).await.unwrap();
    until("the session record to reach the replica", || async {
        match command::<i64>(&replica, "EXISTS", vec![key.to_owned()]).await {
            Ok(1) => Ok(()),
            other => Err(format!("{other:?}")),
        }
    })
    .await;
    owner.quit().await.unwrap();
    replica.quit().await.unwrap();
}

/// 终止持有会话记录的主节点后，副本晋升接管，同一 Cookie 无需重启进程即可继续读写已同步的计数。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL, KXED_TEST_REDIS_CLUSTER_CONTAINER_PREFIX and the redis-cluster compose profile"]
async fn a_primary_failover_keeps_sessions_readable_and_writable() {
    let url = env(URL);
    let mut running = app(&url).await;
    let reader = running.state::<SessionReader>().unwrap();
    let (cookie, id, key) = fresh(&running).await;
    assert_eq!(visit(&running, "/", &cookie).await.body, "1");
    let primaries = primaries(password(&url)).await;
    let primary = owner(&primaries, &key).await;
    for (_, client) in primaries {
        client.quit().await.unwrap();
    }
    replicated(primary, &key, password(&url)).await;

    let container = format!("{}{primary}", env(CONTAINER_PREFIX));
    docker(&["kill", &container]);
    let recovered: u64 = until(
        "the session to be read and written after failover",
        || async {
            let after = visit(&running, "/", &cookie).await;
            match after.status {
                StatusCode::OK => Ok(after.body.parse().unwrap()),
                status => Err(format!("{status} {}", after.body)),
            }
        },
    )
    .await;
    assert!(
        recovered >= 2,
        "the replicated counter survives failover: {recovered}"
    );
    let next = visit(&running, "/", &cookie).await;
    assert_eq!(next.body, (recovered + 1).to_string());
    rejoin_cluster(&container, primary, password(&url)).await;
    reader.delete(id).await.unwrap();
    running.shutdown().await.unwrap();
}

/// 同一会话的记录键与租约键通过 `{<SessionKey>}` 绑定到同一主节点，跨主节点并发租约获取与原子释放正常。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL and the redis-cluster compose profile"]
async fn session_leases_co_locate_with_records_across_all_primaries() {
    let url = env(URL);
    let mut running = harness(&url).boot().await.unwrap();
    let pool = running.state::<RedisPool>().unwrap();
    let store = RedisSessionStore::new(pool.as_ref().clone());
    let record = StoredRecord {
        bytes: b"{}".to_vec(),
        expiry: OffsetDateTime::now_utc() + time::Duration::minutes(5),
        class: SessionClass::Anonymous,
    };
    let keys: Vec<SessionKey> = (0..36).map(|_| SessionKey::of(&Id::default())).collect();
    let primaries = primaries(password(&url)).await;
    let mut seen_primaries = BTreeMap::new();

    for key in &keys {
        assert!(store.create(*key, &record).await.unwrap());
        assert!(
            store
                .try_lease(*key, 1, std::time::Duration::from_secs(30))
                .await
                .unwrap()
        );
        assert!(
            !store
                .try_lease(*key, 2, std::time::Duration::from_secs(30))
                .await
                .unwrap()
        );
        let record_port = owner(&primaries, &store.record_key(*key)).await;
        let lease_port = owner(&primaries, &store.lease_key(*key)).await;
        assert_eq!(
            record_port, lease_port,
            "record and lease must share primary"
        );
        *seen_primaries.entry(record_port).or_insert(0_u32) += 1;

        // 错误的 owner 不能释放，正确 owner 释放后可重新获取。
        store.release_lease(*key, 2).await.unwrap();
        assert!(
            !store
                .try_lease(*key, 2, std::time::Duration::from_secs(30))
                .await
                .unwrap()
        );
        store.release_lease(*key, 1).await.unwrap();
        assert!(
            store
                .try_lease(*key, 2, std::time::Duration::from_secs(30))
                .await
                .unwrap()
        );
        store.release_lease(*key, 2).await.unwrap();
        store.delete(*key).await.unwrap();
    }
    assert_eq!(seen_primaries.len(), 3, "{seen_primaries:?}");
    for (_, client) in primaries {
        client.quit().await.unwrap();
    }
    running.shutdown().await.unwrap();
}
