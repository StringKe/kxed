//! 请求记录：业务请求经准入层的 span 与响应事件进入 `InspectPlugin` 的缓冲，只带路由模板、方法、状态码与 `x-request-id`，query string、`Authorization`、cookie 与请求体都不进记录；SQL 只留语句形状；运维端口上的请求不记。

use super::request_log::logging_runtime;
use super::shutdown::{read_until, serve_http_as};
use super::*;
use crate::server::HttpListener;
use kxed_plugins::inspect::{InspectPlugin, InspectedRequests};
use tracing_subscriber::layer::SubscriberExt as _;

const SECRETS: [&str; 5] = [
    "secret-query",
    "secret-token",
    "secret-cookie",
    "secret-body",
    "secret-literal",
];

async fn post(addr: SocketAddr, request_id: &str) -> String {
    let mut client = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let body = "note=secret-body";
    let request = format!(
        "POST /orders/7?token=secret-query HTTP/1.1\r\nHost: {addr}\r\nx-request-id: {request_id}\r\nAuthorization: Bearer secret-token\r\nCookie: session=secret-cookie\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    tokio::io::AsyncWriteExt::write_all(&mut client, request.as_bytes())
        .await
        .expect("request");
    read_until(&mut client, "\r\n\r\n").await
}

/// 模拟 `kxed-plugins::seaorm` 每条语句后写的事件：手写 SQL 里内联的字面量在记录里只剩 `?`。
async fn order(body: String) -> &'static str {
    tracing::trace!(
        target: "kxed_plugins::seaorm::query_metrics",
        sql = "SELECT * FROM orders WHERE id = $1 AND note = 'secret-literal'",
        backend = "postgres",
        elapsed_ms = 0.25,
        failed = false,
        "SQL statement executed"
    );
    tracing::warn!(bytes = body.len(), "stock below threshold");
    "created"
}

#[tokio::test]
async fn business_requests_are_recorded_without_query_credentials_or_body() {
    let subscriber = tracing_subscriber::registry().with(kxed_plugins::inspect::layer());
    let _subscriber = tracing::subscriber::set_default(subscriber);
    kxed_core::testing::pin_callsite_interest();
    let mut inspect = kxed_core::testing::PluginHarness::new()
        .config_override("inspect.enabled", true)
        .plugin(InspectPlugin::new())
        .boot()
        .await
        .unwrap();
    let requests = inspect.state::<InspectedRequests>().expect("recording");
    let runtime = logging_runtime(TransportLimits::default()).await;
    let orders = || AxumRouter::new().route("/orders/{id}", kxed_core::http::post(order));
    let business = serve_http_as(&runtime, orders(), HttpListener::Business).await;
    let operations = serve_http_as(&runtime, orders(), HttpListener::Operations).await;
    assert!(
        post(business, "inspect-1")
            .await
            .starts_with("HTTP/1.1 200")
    );
    assert!(
        post(operations, "inspect-ops")
            .await
            .starts_with("HTTP/1.1 200")
    );
    runtime.shutdown().await.expect("shutdown");
    inspect.shutdown().await.unwrap();

    let recorded = requests.page(None, 10);
    assert_eq!(recorded.len(), 1, "only the business request: {recorded:?}");
    let request = &recorded[0];
    assert_eq!(
        (
            request.method.as_str(),
            request.route.as_str(),
            request.status
        ),
        ("POST", "/orders/{id}", 200)
    );
    assert_eq!(request.request_id, "inspect-1");
    assert_eq!(request.statement_count, 1);
    assert_eq!(
        request.statements[0].sql,
        "SELECT * FROM orders WHERE id = $1 AND note = ?"
    );
    assert_eq!(request.logs[0].level, "WARN");
    assert!(
        request.logs[0].message.starts_with("stock below threshold"),
        "{request:?}"
    );
    let written = format!("{request:?}");
    for secret in SECRETS {
        assert!(!written.contains(secret), "{secret} leaked: {written}");
    }
}
