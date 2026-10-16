//! handler 内 `RateLimiter`：README 的登录写法（check 占一次、成功 clear）与 peek、hit、clear 的机制，
//! 进程内与 Redis 两个后端跑同一组断言；Redis 卡住超过 `backend_timeout` 时 HTTP 层与 handler 内都拒绝，恢复后不重启即回到放行。

use super::support::from_peer;
use crate::{AppCtxRateLimiter, RateLimitError, RateLimiter, RateQuota, SecurityPlugin};
use axum::body::Body;
use axum::http::header::RETRY_AFTER;
use axum::http::{Request, StatusCode};
use axum::routing::post;
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{source_prefix, AppCtx, AppErr, ClientIp};
use std::net::{IpAddr, Ipv6Addr};
use std::time::Duration;
use tower::ServiceExt;

static LOGIN: RateQuota = RateQuota::per_minute("login-failures", 3, 3);

/// 与 README 相同的登录写法：key 是用户名加聚合后的来源，校验前 check 占一次，密码错误保留，成功 clear。
async fn login(ctx: AppCtx, ClientIp(ip): ClientIp, body: String) -> Result<&'static str, AppErr> {
    let (account, password) = body.split_once(':').unwrap_or((body.as_str(), ""));
    let key = format!("{account}|{}", source_prefix(ip));
    let limiter = ctx.rate_limiter()?;
    limiter.check(&LOGIN, &key).await?;
    if password == "right" {
        limiter.clear(&LOGIN, &key).await?;
        return Ok("welcome");
    }
    Err(AppErr::new(StatusCode::UNAUTHORIZED, "wrong password"))
}

async fn attempt(running: &RunningPluginHarness, body: &str) -> (StatusCode, Option<u64>) {
    try_login(running.http().unwrap(), [10, 0, 0, 1], body).await
}

async fn try_login(http: Router, peer: impl Into<IpAddr>, body: &str) -> (StatusCode, Option<u64>) {
    let request = Request::post("/login")
        .body(Body::from(body.to_owned()))
        .unwrap();
    let response = http.oneshot(from_peer(request, peer)).await.unwrap();
    let retry = response
        .headers()
        .get(RETRY_AFTER)
        .map(|value| value.to_str().unwrap().parse().unwrap());
    (response.status(), retry)
}

/// 两个后端的共同机制（先 peek、失败才 hit 允许在途请求超额，不是登录写法）：peek 不改变计数，hit 整笔扣或整笔不扣，clear 后马上回到满额。
async fn peek_hit_clear(limiter: &RateLimiter, account: &str, other: &str) {
    let full = limiter.peek(&LOGIN, account).await.unwrap();
    assert_eq!((full.remaining(), full.retry_after()), (3, Duration::ZERO));
    for _ in 0..5 {
        assert_eq!(limiter.peek(&LOGIN, account).await.unwrap(), full);
    }

    let after = limiter.hit(&LOGIN, account, 2).await.unwrap();
    assert_eq!(
        (after.remaining(), after.retry_after()),
        (1, Duration::ZERO)
    );
    assert_eq!(limiter.peek(&LOGIN, account).await.unwrap().remaining(), 1);
    match limiter.hit(&LOGIN, account, 2).await {
        Err(RateLimitError::Limited { retry_after }) => {
            assert!(retry_after > Duration::from_secs(10), "{retry_after:?}");
            assert!(retry_after <= Duration::from_secs(20), "{retry_after:?}");
        }
        other => panic!("a cost that does not fit must be refused whole: {other:?}"),
    }
    assert_eq!(limiter.peek(&LOGIN, account).await.unwrap().remaining(), 1);

    let empty = limiter.hit(&LOGIN, account, 1).await.unwrap();
    assert_eq!(empty.remaining(), 0);
    assert!(empty.retry_after() > Duration::from_secs(10));
    assert!(matches!(
        empty.ensure_remaining(),
        Err(RateLimitError::Limited { .. })
    ));
    assert!(matches!(
        limiter.check(&LOGIN, account).await,
        Err(RateLimitError::Limited { .. })
    ));
    assert_eq!(
        limiter.hit(&LOGIN, account, 0).await.unwrap().remaining(),
        0
    );

    assert_eq!(limiter.peek(&LOGIN, other).await.unwrap().remaining(), 3);
    limiter.clear(&LOGIN, account).await.unwrap();
    assert_eq!(limiter.peek(&LOGIN, account).await.unwrap(), full);
    limiter.clear(&LOGIN, account).await.unwrap();
    assert_eq!(
        limiter.hit(&LOGIN, account, 3).await.unwrap().remaining(),
        0
    );
}

#[tokio::test]
async fn process_backend_peeks_hits_and_clears() {
    peek_hit_clear(&RateLimiter::process_local(), "account-1", "account-2").await;
}

/// 超过 burst 的 cost 在额度回满时也放不下，直接拒绝，不在计数表里留下 key。
#[tokio::test]
async fn a_cost_above_burst_is_limited_without_counting() {
    let limiter = RateLimiter::process_local();
    match limiter.hit(&LOGIN, "account-1", 4).await {
        Err(RateLimitError::Limited { retry_after }) => {
            assert_eq!(retry_after, Duration::from_secs(20));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        limiter.peek(&LOGIN, "account-1").await.unwrap().remaining(),
        3
    );
}

async fn boot() -> RunningPluginHarness {
    PluginHarness::new()
        .config_override("security.rate_limit.requests_per_second", 1_000)
        .config_override("security.rate_limit.burst", 1_000)
        .plugin(SecurityPlugin::new())
        .boot_http(Router::new().route("/login", post(login)), None)
        .await
        .unwrap()
}

#[tokio::test]
async fn login_failures_lock_out_and_a_success_clears_them() {
    let mut running = boot().await;
    for _ in 0..2 {
        assert_eq!(
            attempt(&running, "alice:wrong").await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(attempt(&running, "alice:right").await.0, StatusCode::OK);
    for _ in 0..3 {
        assert_eq!(
            attempt(&running, "alice:wrong").await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    let (status, retry) = attempt(&running, "alice:right").await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(matches!(retry, Some(1..=20)), "{retry:?}");
    assert_eq!(
        attempt(&running, "bob:wrong").await.0,
        StatusCode::UNAUTHORIZED
    );
    running.shutdown().await.unwrap();
}

/// check 在校验密码之前原子地占额度，同时发出的一批错误密码只有 burst 个走到校验。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_wrong_passwords_never_pass_the_burst() {
    let mut running = boot().await;
    let mut attempts = tokio::task::JoinSet::new();
    for _ in 0..12 {
        let http = running.http().unwrap();
        attempts.spawn(async move { try_login(http, [10, 0, 0, 1], "alice:wrong").await.0 });
    }
    let mut checked = attempts.join_all().await;
    checked.retain(|status| *status != StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(checked, [StatusCode::UNAUTHORIZED; 3]);
    running.shutdown().await.unwrap();
}

/// 同一 /64 的两个地址落到同一个 key，换地址后缀拿不到新额度；另一个 /64 各自计数。
#[tokio::test]
async fn addresses_in_one_ipv6_64_share_the_login_key() {
    let mut running = boot().await;
    let http = running.http().unwrap();
    let address = |text: &str| text.parse::<Ipv6Addr>().unwrap();
    for suffix in ["2001:db8::1", "2001:db8::2", "2001:db8::ffff:3"] {
        let (status, _) = try_login(http.clone(), address(suffix), "alice:wrong").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let (status, _) = try_login(http.clone(), address("2001:db8::4"), "alice:wrong").await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    let (status, _) = try_login(http, address("2001:db8:0:1::1"), "alice:wrong").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    running.shutdown().await.unwrap();
}

#[cfg(feature = "storage-redis")]
mod shared {
    use super::{attempt, login, peek_hit_clear};
    use crate::{
        RateLimitError, RateLimiter, SecurityMetrics, SecurityPlugin, SecurityRejectReason,
    };
    use axum::http::StatusCode;
    use axum::routing::post;
    use axum::Router;
    use kxed_core::testing::{PluginHarness, RunningPluginHarness, EVENT_LIMIT};
    use kxed_plugin_redis::RedisPlugin;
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
        PluginHarness::new()
            .config_override("redis.url", url)
            .config_override("redis.reconnect_initial_backoff", "10ms")
            .config_override("redis.reconnect_max_backoff", "50ms")
            .config_override("security.rate_limit.backend", "redis")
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
    async fn shared_backend_peeks_hits_and_clears_like_the_process_backend() {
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
    async fn shared_backend_outage_fails_closed_and_recovers_without_restart() {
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
        assert_eq!(metrics.rejects(SecurityRejectReason::RateBackend), 1);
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
}
