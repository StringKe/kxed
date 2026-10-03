//! `SecurityPlugin::redis()`：两个独立启动的 plugin 实例代表两个进程，扣同一个 Redis 计数。

use super::support::from_peer;
use crate::{SecurityMetrics, SecurityPlugin, SecurityReject};
use axum::body::Body;
use axum::http::header::RETRY_AFTER;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_plugin_redis::RedisPlugin;
use serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};
use tower::ServiceExt;

#[tokio::test]
async fn the_shared_rate_limit_requires_the_redis_plugin() {
    let error = PluginHarness::new()
        .plugin(SecurityPlugin::redis())
        .boot()
        .await
        .err()
        .expect("missing Redis capability must fail")
        .to_string();
    assert!(error.contains("RedisCapability"), "{error}");
}

async fn process(url: &str) -> RunningPluginHarness {
    let routes = Router::new()
        .route("/", get(|| async { "ok" }))
        .route("/login", get(|| async { "login" }));
    PluginHarness::new()
        .config_override("redis.url", url)
        .config_override("security.rate_limit.requests_per_second", 1)
        .config_override("security.rate_limit.burst", 3)
        .config_override(
            "security.rate_limit.routes",
            json!([{"path_prefix": "/login", "requests_per_second": 1, "burst": 1}]),
        )
        .config_override("security.rate_limit.redis_timeout_ms", 2_000)
        .plugin(RedisPlugin::new())
        .plugin(SecurityPlugin::redis())
        .boot_http(routes, None)
        .await
        .unwrap()
}

async fn send(
    running: &RunningPluginHarness,
    path: &str,
    peer: [u8; 4],
) -> (StatusCode, Option<String>) {
    let request = from_peer(Request::get(path).body(Body::empty()).unwrap(), peer);
    let response = running.http().unwrap().oneshot(request).await.unwrap();
    let retry = response
        .headers()
        .get(RETRY_AFTER)
        .map(|value| value.to_str().unwrap().to_owned());
    (response.status(), retry)
}

/// 每次运行换一组来源地址，上一轮留在 Redis 里、尚未到期的计数不影响本轮。
fn peers() -> [[u8; 4]; 3] {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos()
        .to_be_bytes();
    [1, 2, 3].map(|last| [10, nanos[1], nanos[2], last])
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_REDIS_URL pointing to a dedicated Redis or Valkey"]
async fn processes_share_one_rate_limit_counter_in_redis() {
    let url = std::env::var("KXED_TEST_REDIS_URL")
        .expect("set KXED_TEST_REDIS_URL to a dedicated Redis or Valkey");
    let mut first = process(&url).await;
    let mut second = process(&url).await;
    let [busy, quiet, login] = peers();

    for _ in 0..3 {
        assert_eq!(send(&first, "/", busy).await.0, StatusCode::OK);
    }
    let (status, retry) = send(&second, "/", busy).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(matches!(retry.as_deref(), Some("1" | "2")), "{retry:?}");
    assert_eq!(send(&second, "/", quiet).await.0, StatusCode::OK);

    assert_eq!(send(&first, "/login", login).await.0, StatusCode::OK);
    assert_eq!(
        send(&second, "/login", login).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(send(&second, "/", login).await.0, StatusCode::OK);

    let metrics = second.require_state::<SecurityMetrics>().unwrap();
    assert_eq!(metrics.rejects(SecurityReject::RateLimit), 2);
    assert_eq!(metrics.rejects(SecurityReject::RateBackend), 0);
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}
