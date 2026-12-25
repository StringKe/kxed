//! `security.rate_limit.backend = "redis"` 在真实 Redis Cluster 与 Sentinel 上的共享计数与主节点故障切换；拓扑由仓库根 `compose.yaml` 的 `redis-cluster`、`redis-sentinel` profile 提供，两个独立启动的 harness 代表两个进程。

#![cfg(feature = "security-redis")]

mod cluster;
#[path = "../../common/redis_topology/mod.rs"]
mod redis_topology;
mod sentinel;

use kxed_core::http::Body;
use kxed_core::http::ConnectInfo;
use kxed_core::http::Router;
use kxed_core::http::get;
use kxed_core::http::header::RETRY_AFTER;
use kxed_core::http::{Request, StatusCode};
use kxed_core::testing::{EVENT_LIMIT, PluginHarness, RunningPluginHarness, geometric_midpoint};
use kxed_plugins::redis::RedisPlugin;
use kxed_plugins::security::{
    RateLimiter, RateQuota, SecurityMetrics, SecurityPlugin, SecurityRejectReason,
};
use serde_json::json;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 与下面写进配置的 `security.rate_limit.backend_timeout` 一致，用来给故障期间的 503 定上界。
const BACKEND_TIMEOUT: Duration = Duration::from_millis(300);
static QUOTA: RateQuota = RateQuota::per_minute("topology", 3, 3);

#[derive(Clone, Copy)]
enum Limits {
    /// 全局每秒 1 次、burst 3：几次请求就能看到另一个进程扣过的计数。
    Tight,
    /// 故障切换期间反复请求同一来源，不让 429 掩盖 503 与恢复。
    Loose,
}

async fn process(url: &str, limits: Limits) -> RunningPluginHarness {
    let (requests_per_second, burst) = match limits {
        Limits::Tight => (1, 3),
        Limits::Loose => (1_000, 1_000),
    };
    let routes = Router::new()
        .route("/", get(|| async { "ok" }))
        .route("/login", get(|| async { "login" }));
    PluginHarness::new()
        .config_override("redis.url", url)
        // 分区期间发出的命令卡在已断的连接上，unresponsive 检查按这个期限换连接；默认 5s 时随后 shutdown 的 QUIT 会排在它们后面超时。
        .config_override("redis.command_timeout", "500ms")
        .config_override("redis.reconnect_initial_backoff", "10ms")
        .config_override("redis.reconnect_max_backoff", "50ms")
        .config_override("security.rate_limit.backend", "redis")
        .config_override("security.rate_limit.on_backend_failure", "reject")
        .config_override(
            "security.rate_limit.requests_per_second",
            requests_per_second,
        )
        .config_override("security.rate_limit.burst", burst)
        .config_override(
            "security.rate_limit.routes",
            json!([{"path_prefix": "/login", "requests_per_second": 1, "burst": 1}]),
        )
        .config_override("security.rate_limit.backend_timeout", "300ms")
        .plugin(RedisPlugin::new())
        .plugin(SecurityPlugin::new())
        .boot_http(routes, None)
        .await
        .unwrap()
}

async fn send(
    running: &RunningPluginHarness,
    path: &str,
    peer: Ipv4Addr,
) -> (StatusCode, Option<String>) {
    let mut request = Request::get(path).body(Body::empty()).unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from((peer, 40_000))));
    let response = running.http().unwrap().call_oneshot(request).await;
    let retry = response
        .headers()
        .get(RETRY_AFTER)
        .map(|value| value.to_str().unwrap().to_owned());
    (response.status(), retry)
}

/// 每次运行换一段来源地址，上一轮留在 Redis 里、尚未到期的计数不影响本轮。
fn peers() -> Vec<Ipv4Addr> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos()
        .to_be_bytes();
    (1..=254)
        .map(|last| Ipv4Addr::new(10, nanos[1], nanos[2], last))
        .collect()
}

/// README「来源 key 与限流」写明的全局档 key；来源地址是 hash tag，同一来源的各档落在同一个 slot。
fn global_key(peer: Ipv4Addr) -> String {
    format!("kxed:security:rate:{{{peer}}}:*")
}

fn unique(name: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{name}-{nanos}")
}

fn rejects(running: &RunningPluginHarness, reason: SecurityRejectReason) -> u64 {
    running
        .require_state::<SecurityMetrics>()
        .unwrap()
        .reject_total(reason)
}

/// 验证单个来源打满全局档后跨进程返回 429，且 `/login` 同时扣减同槽位的全局档与路径前缀分档而不触发 `CROSSSLOT`。
async fn shares_global_and_route_tiers(
    first: &RunningPluginHarness,
    second: &RunningPluginHarness,
    busy: Ipv4Addr,
    login: Ipv4Addr,
) {
    for attempt in 0..3 {
        let (status, retry) = send(first, "/", busy).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{busy} attempt {attempt}: {retry:?}"
        );
    }
    let (status, retry) = send(second, "/", busy).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{busy}: {retry:?}");
    assert!(matches!(retry.as_deref(), Some("1" | "2")), "{retry:?}");

    assert_eq!(
        send(first, "/login", login).await.0,
        StatusCode::OK,
        "{login}"
    );
    assert_eq!(
        send(second, "/login", login).await.0,
        StatusCode::TOO_MANY_REQUESTS,
        "{login}"
    );
    assert_eq!(send(second, "/", login).await.0, StatusCode::OK, "{login}");
}

/// handler 内 `RateLimiter` 的计数跨进程可见：一个进程 hit，另一个 peek 到同一余量，clear 后两边回满。
async fn shares_handler_counters(first: &RateLimiter, second: &RateLimiter, accounts: usize) {
    for index in 0..accounts {
        let account = unique(&format!("account-{index}"));
        let hit = first.hit(&QUOTA, &account, 1).await;
        assert_eq!(hit.map(|status| status.remaining()), Ok(2), "{account}");
        let peeked = second.peek(&QUOTA, &account).await;
        assert_eq!(peeked.map(|status| status.remaining()), Ok(2), "{account}");
        second.clear(&QUOTA, &account).await.unwrap();
        let peeked = first.peek(&QUOTA, &account).await;
        assert_eq!(peeked.map(|status| status.remaining()), Ok(3), "{account}");
    }
}

/// 一次请求只能放行或在 `backend_timeout` 量级内得到带 `Retry-After: 1` 的 503；返回是否放行。
async fn bounded(running: &RunningPluginHarness, peer: Ipv4Addr) -> bool {
    let bound = geometric_midpoint(BACKEND_TIMEOUT, EVENT_LIMIT);
    let sent = Instant::now();
    let (status, retry) = send(running, "/", peer).await;
    let took = sent.elapsed();
    match status {
        StatusCode::OK => true,
        StatusCode::SERVICE_UNAVAILABLE => {
            assert_eq!(
                retry.as_deref(),
                Some("1"),
                "a backend 503 carries Retry-After: 1"
            );
            assert!(
                took <= bound,
                "a backend 503 took {took:?}, above {bound:?}"
            );
            false
        }
        other => {
            panic!("only 200 or 503 are expected while Redis is failing, got {other} {retry:?}")
        }
    }
}

/// 反复请求直到两个进程都放行且累计见过 503（`unavailable` 是此前已见的数目），累计数与 `rate_backend` 计数核对。
async fn recovers(
    first: &RunningPluginHarness,
    second: &RunningPluginHarness,
    peer: Ipv4Addr,
    mut unavailable: u32,
) {
    let started = Instant::now();
    let recovered = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let mut passed = 0;
            for running in [first, second] {
                if bounded(running, peer).await {
                    passed += 1;
                } else {
                    unavailable += 1;
                }
            }
            if passed == 2 && unavailable > 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        recovered.is_ok(),
        "both processes must pass again within EVENT_LIMIT after at least one 503; saw {unavailable} 503s"
    );
    println!(
        "{peer}: {unavailable} rate backend 503s, both processes passing again after {:?}",
        started.elapsed()
    );
    let backend = rejects(first, SecurityRejectReason::RateBackend)
        + rejects(second, SecurityRejectReason::RateBackend);
    assert_eq!(backend, u64::from(unavailable));
}

/// 两个进程与整个拓扑分区期间每个请求都是有界的 503，分区解除后不重启即回到放行，分档计数照常跨进程。
async fn rides_out_partition(
    first: &RunningPluginHarness,
    second: &RunningPluginHarness,
    peer: Ipv4Addr,
    partition: redis_topology::Partition,
) {
    let mut unavailable = 0;
    for _ in 0..3 {
        for running in [first, second] {
            assert!(
                !bounded(running, peer).await,
                "a partitioned backend must not pass requests"
            );
            unavailable += 1;
        }
    }
    partition.heal().await;
    recovers(first, second, peer, unavailable).await;
    route_tier_counts_across_processes(first, second, peer).await;
}

/// 主节点被 kill 后，每个请求要么放行，要么是有界的 503；故障切换完成后两个进程都回到放行。
/// 新主节点没有缓存脚本，恢复本身证明 `NOSCRIPT` 后的重发落到了 key 所在节点。
async fn rides_out_failover(
    first: &RunningPluginHarness,
    second: &RunningPluginHarness,
    peer: Ipv4Addr,
) {
    recovers(first, second, peer, 0).await;
    route_tier_counts_across_processes(first, second, peer).await;
}

async fn route_tier_counts_across_processes(
    first: &RunningPluginHarness,
    second: &RunningPluginHarness,
    peer: Ipv4Addr,
) {
    assert_eq!(send(first, "/login", peer).await.0, StatusCode::OK);
    assert_eq!(
        send(second, "/login", peer).await.0,
        StatusCode::TOO_MANY_REQUESTS,
        "the route tier keeps counting across processes after recovery"
    );
}
