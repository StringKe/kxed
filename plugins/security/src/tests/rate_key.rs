use super::support::{from_peer, repository, secured_with, TestApp};
use crate::SecurityPlugin;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::Router;
use serde_json::json;
use tower::ServiceExt;

const ALICE: [u8; 4] = [198, 51, 100, 1];
const BOB: [u8; 4] = [198, 51, 100, 2];

async fn app() -> TestApp {
    let plugin = SecurityPlugin::new().rate_limit_key(|headers| {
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

async fn send(app: &TestApp, client: Option<&str>, peer: [u8; 4]) -> StatusCode {
    let mut request = Request::builder().uri("/");
    if let Some(client) = client {
        request = request.header("x-authenticated-client", client);
    }
    let request = from_peer(request.body(Body::empty()).unwrap(), peer);
    app.http.clone().oneshot(request).await.unwrap().status()
}

#[tokio::test]
async fn an_application_key_is_counted_across_peers() {
    let mut app = app().await;
    assert_eq!(send(&app, Some("tenant-a"), ALICE).await, StatusCode::OK);
    assert_eq!(
        send(&app, Some("tenant-a"), BOB).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    // bucket 按进程随机 hash 分配，65536 个 bucket 下两个 key 撞到同一 bucket 的概率是 1/65536。
    assert_eq!(send(&app, Some("tenant-b"), ALICE).await, StatusCode::OK);
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn requests_without_an_application_key_fall_back_to_the_peer() {
    let mut app = app().await;
    assert_eq!(send(&app, None, ALICE).await, StatusCode::OK);
    assert_eq!(send(&app, None, ALICE).await, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(send(&app, None, BOB).await, StatusCode::OK);
    app.manager.shutdown().await.unwrap();
}
