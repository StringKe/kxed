//! 重定向只在同一 origin 内跟随：跨 origin 的 3xx 原样交给调用方，上游不能把请求转到内网地址。

use crate::{Upstream, client, serve};
use axum::Router;
use axum::http::{StatusCode, header};
use axum::routing::get;
use kxed_core::CallFailure;
use kxed_plugins::http_client::RedirectPolicy;
use std::time::Duration;

const QUICK: Duration = Duration::from_millis(500);

async fn redirector(target: String) -> String {
    let router = Router::new()
        .route(
            "/hop",
            get(|| async { (StatusCode::FOUND, [(header::LOCATION, "/rate")]) }),
        )
        .route("/rate", get(|| async { r#"{"usd":7.1}"# }))
        .route(
            "/away",
            get(move || {
                let target = target.clone();
                async move { (StatusCode::FOUND, [(header::LOCATION, target)]) }
            }),
        );
    serve(router).await
}

#[tokio::test]
async fn a_same_origin_redirect_is_followed() {
    let base = redirector("http://127.0.0.1:9/unused".to_owned()).await;
    let rate: serde_json::Value = client(QUICK)
        .get(&format!("{base}/hop"))
        .receive_json()
        .await
        .unwrap();
    assert_eq!(rate["usd"], 7.1);
}

/// 没有打开公网过滤时，`Limited` 照旧跨源跟到内网地址。
#[tokio::test]
async fn a_limited_redirect_without_the_public_filter_reaches_loopback() {
    let internal = Upstream::answering(StatusCode::OK, "metadata").await;
    let base = redirector(internal.url("/latest/meta-data")).await;
    let body = client(QUICK)
        .get(&format!("{base}/away"))
        .redirect(RedirectPolicy::Limited(3))
        .receive_text()
        .await
        .unwrap();
    assert_eq!((body.as_str(), internal.hits()), ("metadata", 1));
}

#[tokio::test]
async fn a_cross_origin_redirect_is_returned_instead_of_followed() {
    let internal = Upstream::answering(StatusCode::OK, "metadata").await;
    let base = redirector(internal.url("/latest/meta-data")).await;
    let response = client(QUICK)
        .get(&format!("{base}/away"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(
        response.header("location"),
        Some(internal.url("/latest/meta-data").as_str())
    );
    assert_eq!(internal.hits(), 0);

    let error = client(QUICK)
        .get(&format!("{base}/away"))
        .receive_text()
        .await
        .unwrap_err();
    assert_eq!(error.status(), Some(StatusCode::FOUND));
    assert_eq!(error.code(), "http_client_rejected");
    assert_eq!(internal.hits(), 0);
}
