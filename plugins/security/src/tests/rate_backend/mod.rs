//! handler 内 `RateLimiter`：README 的登录写法（check 占一次、成功 clear）与 peek、hit、clear 的机制，
//! 进程内与 Redis 两个后端跑同一组断言；Redis 卡住超过 `backend_timeout` 时 HTTP 层与 handler 内都拒绝，恢复后不重启即回到放行。

#[cfg(feature = "storage-redis")]
mod shared;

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
