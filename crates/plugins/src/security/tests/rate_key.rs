use super::support::{TestApp, from_peer, repository, secured_with};
use crate::security::SecurityPlugin;
use kxed_core::http::Body;
use kxed_core::http::Router;
use kxed_core::http::get;
use kxed_core::http::{Request, StatusCode};
use serde_json::json;
use std::net::IpAddr;

const ALICE: [u8; 4] = [198, 51, 100, 1];
const BOB: [u8; 4] = [198, 51, 100, 2];
const CAROL: [u8; 4] = [198, 51, 100, 3];
const DAVE: [u8; 4] = [198, 51, 100, 4];

async fn app() -> TestApp {
    let plugin = SecurityPlugin::new().with_rate_limit_key(|headers| {
        headers
            .get("x-authenticated-client")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    });
    let overrides = [
        ("security.rate_limit.requests_per_second", json!(1)),
        ("security.rate_limit.burst", json!(1)),
        ("security.trusted_proxy.rate_key_buckets", json!(65_536)),
    ];
    let routes = Router::new().route("/", get(|| async { "ok" }));
    secured_with(plugin, repository(&overrides), routes, None).await
}

async fn send(app: &TestApp, client: Option<&str>, peer: impl Into<IpAddr>) -> StatusCode {
    let mut request = Request::builder().uri("/");
    if let Some(client) = client {
        request = request.header("x-authenticated-client", client);
    }
    let request = from_peer(request.body(Body::empty()).unwrap(), peer);
    app.http.call_oneshot(request).await.status()
}

/// 生产限流用进程随机 `RandomState` 映射到 65536 桶；验证 3 个独立来源不全与主来源撞桶（全撞概率 1/65536^3）且各自独立计数。
async fn assert_independent_bucket(app: &TestApp, candidates: &[(Option<&str>, IpAddr)]) {
    for &(client, peer) in candidates {
        let first = send(app, client, peer).await;
        if first == StatusCode::OK {
            assert_eq!(send(app, client, peer).await, StatusCode::TOO_MANY_REQUESTS);
            return;
        }
        assert_eq!(first, StatusCode::TOO_MANY_REQUESTS);
    }
    panic!(
        "all {} independent sources were rate-limited",
        candidates.len()
    );
}

#[tokio::test]
async fn an_application_key_is_counted_across_peers() {
    let mut app = app().await;
    assert_eq!(send(&app, Some("tenant-a"), ALICE).await, StatusCode::OK);
    assert_eq!(
        send(&app, Some("tenant-a"), BOB).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_independent_bucket(
        &app,
        &[
            (Some("tenant-b"), ALICE.into()),
            (Some("tenant-c"), ALICE.into()),
            (Some("tenant-d"), ALICE.into()),
        ],
    )
    .await;
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn requests_without_an_application_key_fall_back_to_the_peer() {
    let mut app = app().await;
    assert_eq!(send(&app, None, ALICE).await, StatusCode::OK);
    assert_eq!(send(&app, None, ALICE).await, StatusCode::TOO_MANY_REQUESTS);
    assert_independent_bucket(
        &app,
        &[
            (None, BOB.into()),
            (None, CAROL.into()),
            (None, DAVE.into()),
        ],
    )
    .await;
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn ipv6_peers_in_one_64_share_a_key() {
    let mut app = app().await;
    let host: [u16; 8] = [0x2001, 0xdb8, 1, 2, 0, 0, 0, 1];
    let rotated: [u16; 8] = [0x2001, 0xdb8, 1, 2, 0xabcd, 0x1234, 0x5678, 0x9abc];
    assert_eq!(send(&app, None, host).await, StatusCode::OK);
    assert_eq!(
        send(&app, None, rotated).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_independent_bucket(
        &app,
        &[
            (None, [0x2001, 0xdb8, 1, 3, 0, 0, 0, 1].into()),
            (None, [0x2001, 0xdb8, 1, 4, 0, 0, 0, 1].into()),
            (None, [0x2001, 0xdb8, 1, 5, 0, 0, 0, 1].into()),
        ],
    )
    .await;
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_ipv4_mapped_peer_counts_as_its_ipv4_address() {
    let mut app = app().await;
    let mapped = IpAddr::from([0_u16, 0, 0, 0, 0, 0xffff, 0xc633, 0x6401]);
    assert_eq!(send(&app, None, ALICE).await, StatusCode::OK);
    assert_eq!(
        send(&app, None, mapped).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    app.manager.shutdown().await.unwrap();
}
