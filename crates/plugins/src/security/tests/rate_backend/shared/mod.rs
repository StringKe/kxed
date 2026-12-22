mod clock;
mod corrupt;

use super::{attempt, login, peek_hit_clear};
use crate::redis::RedisPlugin;
use crate::security::{
    RateLimitError, RateLimiter, SecurityMetrics, SecurityPlugin, SecurityRejectReason,
};
use axum::http::StatusCode;
use axum::routing::post;
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness, EVENT_LIMIT};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

fn redis_url() -> String {
    std::env::var("KXED_TEST_REDIS_URL")
        .expect("set KXED_TEST_REDIS_URL to a dedicated Redis or Valkey")
}

/// 每次运行换一组 key，上一轮留在 Redis 里、尚未到期的计数不影响本轮。
fn unique(name: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{name}-{nanos}")
}

async fn process(url: &str, backend_timeout: &str) -> RunningPluginHarness {
    process_with_policy(url, backend_timeout, "reject").await
}

async fn process_with_policy(
    url: &str,
    backend_timeout: &str,
    policy: &str,
) -> RunningPluginHarness {
    PluginHarness::new()
        .config_override("redis.url", url)
        .config_override("redis.reconnect_initial_backoff", "10ms")
        .config_override("redis.reconnect_max_backoff", "50ms")
        .config_override("security.rate_limit.backend", "redis")
        .config_override("security.rate_limit.on_backend_failure", policy)
        .config_override("security.rate_limit.requests_per_second", 1_000)
        .config_override("security.rate_limit.burst", 1_000)
        .config_override("security.rate_limit.backend_timeout", backend_timeout)
        .plugin(RedisPlugin::new())
        .plugin(SecurityPlugin::new())
        .boot_http(Router::new().route("/login", post(login)), None)
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn shared_redis_backend_peeks_hits_and_clears_like_the_process_backend() {
    let mut running = process(&redis_url(), "2s").await;
    let limiter = running.require_state::<RateLimiter>().unwrap();
    assert_eq!(format!("{limiter:?}"), "RateLimiter { backend: \"redis\" }");
    peek_hit_clear(&limiter, &unique("account"), &unique("other")).await;
    running.shutdown().await.unwrap();
}

/// 转发到真实 Redis 的代理；冻结时扣住客户端发出的字节，相当于 Redis 卡住不回复。
/// 不用 `CLIENT PAUSE`：它停住整个实例，同一测试二进制里并发的其他 Redis 用例会一起失败。
struct Proxy(Arc<watch::Sender<bool>>);

impl Proxy {
    async fn start(upstream: String) -> (Self, String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let frozen = Arc::new(watch::channel(false).0);
        let gate = frozen.clone();
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let Ok(server) = TcpStream::connect(&upstream).await else {
                    continue;
                };
                tokio::spawn(forward(client, server, gate.subscribe()));
            }
        });
        (Self(frozen), address)
    }

    fn freeze(&self, frozen: bool) {
        self.0.send_replace(frozen);
    }
}

async fn forward(client: TcpStream, server: TcpStream, mut gate: watch::Receiver<bool>) {
    let (mut client_read, mut client_write) = client.into_split();
    let (mut server_read, mut server_write) = server.into_split();
    let replies = tokio::spawn(async move {
        let _ = tokio::io::copy(&mut server_read, &mut client_write).await;
    });
    let mut buffer = vec![0_u8; 65_536];
    while let Ok(read @ 1..) = client_read.read(&mut buffer).await {
        if gate.wait_for(|frozen| !*frozen).await.is_err() {
            break;
        }
        if server_write.write_all(&buffer[..read]).await.is_err() {
            break;
        }
    }
    replies.abort();
}

fn authority(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split('/').next().unwrap();
    host.rsplit_once('@')
        .map_or(host, |(_, host)| host)
        .to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn shared_redis_backend_outage_fails_closed_and_recovers_without_restart() {
    let url = redis_url();
    let upstream = authority(&url);
    let (proxy, address) = Proxy::start(upstream.clone()).await;
    let mut running = process(&url.replacen(&upstream, &address, 1), "200ms").await;
    let limiter = running.require_state::<RateLimiter>().unwrap();
    let metrics = running.require_state::<SecurityMetrics>().unwrap();
    let account = unique("account");
    assert_eq!(
        attempt(&running, &format!("{account}:wrong")).await.0,
        StatusCode::UNAUTHORIZED
    );

    proxy.freeze(true);
    let (status, retry) = attempt(&running, &format!("{account}:right")).await;
    assert_eq!((status, retry), (StatusCode::SERVICE_UNAVAILABLE, Some(1)));
    assert_eq!(metrics.reject_total(SecurityRejectReason::RateBackend), 1);
    assert_eq!(
        limiter.peek(&super::LOGIN, &account).await,
        Err(RateLimitError::Unavailable)
    );
    assert_eq!(
        limiter.hit(&super::LOGIN, &account, 1).await,
        Err(RateLimitError::Unavailable)
    );
    assert_eq!(
        limiter.clear(&super::LOGIN, &account).await,
        Err(RateLimitError::Unavailable)
    );

    proxy.freeze(false);
    let recovered = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let fresh = unique("fresh");
            if attempt(&running, &format!("{fresh}:right")).await.0 == StatusCode::OK {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(recovered.is_ok(), "requests pass again once Redis answers");
    let fresh = unique("after");
    assert_eq!(
        limiter
            .peek(&super::LOGIN, &fresh)
            .await
            .unwrap()
            .remaining(),
        3
    );
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn shared_redis_default_local_fallback_keeps_traffic_up_and_preserves_reject_route() {
    use crate::security::tests::support::from_peer;
    use axum::body::Body;
    use axum::http::Request;
    use axum::routing::get;
    use serde_json::json;
    use std::time::Instant;
    use tower::ServiceExt;

    let url = redis_url();
    let upstream = authority(&url);
    let (proxy, address) = Proxy::start(upstream.clone()).await;
    let proxied = url.replacen(&upstream, &address, 1);

    let routes = || {
        Router::new()
            .route("/", get(|| async { "ok" }))
            .route("/strict", get(|| async { "strict" }))
    };
    let mut running = PluginHarness::new()
        .config_override("redis.url", proxied.as_str())
        .config_override("redis.reconnect_initial_backoff", "10ms")
        .config_override("redis.reconnect_max_backoff", "50ms")
        .config_override("security.rate_limit.backend", "redis")
        .config_override("security.rate_limit.requests_per_second", 1)
        .config_override("security.rate_limit.burst", 2)
        .config_override(
            "security.rate_limit.routes",
            json!([{
                "path_prefix": "/strict",
                "requests_per_second": 1,
                "burst": 5,
                "on_backend_failure": "reject"
            }]),
        )
        .config_override("security.rate_limit.backend_timeout", "80ms")
        .plugin(RedisPlugin::new())
        .plugin(SecurityPlugin::new())
        .boot_http(routes(), None)
        .await
        .unwrap();

    let metrics = running.require_state::<SecurityMetrics>().unwrap();
    let limiter = running.require_state::<RateLimiter>().unwrap();
    let send = |path: &'static str, ip: [u8; 4]| {
        let app = running.http().unwrap();
        async move {
            let req = from_peer(Request::get(path).body(Body::empty()).unwrap(), ip);
            app.oneshot(req).await.unwrap().status()
        }
    };

    proxy.freeze(true);
    // 默认 local 策略：普通路由在 Redis 卡死时仍返回 200，且达到本机 burst=2 后触发 429 限流。
    assert_eq!(send("/", [10, 44, 1, 1]).await, StatusCode::OK);
    assert_eq!(send("/", [10, 44, 1, 1]).await, StatusCode::OK);
    assert_eq!(
        send("/", [10, 44, 1, 1]).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    // 显式 reject 的路由直接返回 503；防爆破业务 RateLimiter 同样保持 fail-closed Unavailable。
    assert_eq!(
        send("/strict", [10, 44, 1, 2]).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        limiter.hit(&super::LOGIN, &unique("bf"), 1).await,
        Err(RateLimitError::Unavailable)
    );
    assert!(metrics.rate_backend_fallback_total() >= 3);
    assert!(metrics.reject_total(SecurityRejectReason::RateLimit) >= 1);
    assert_eq!(metrics.reject_total(SecurityRejectReason::RateBackend), 1);

    // 连续 3 次失败已打开熔断：接下来 10 次普通请求直接走本地，总耗时远低于 10 * 80ms。
    const SHORT_CIRCUIT_BURST_BOUND: Duration = Duration::from_millis(200);
    let started = Instant::now();
    for i in 10..20_u8 {
        assert_eq!(send("/", [10, 44, 2, i]).await, StatusCode::OK);
    }
    assert!(
        started.elapsed() < SHORT_CIRCUIT_BURST_BOUND,
        "short-circuited requests must not stack backend_timeout: {:?}",
        started.elapsed()
    );

    proxy.freeze(false);
    running.shutdown().await.unwrap();
}
