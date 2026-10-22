//! `security.trusted_hosts` 只管业务路由：同一端口上的 `/healthz`、`/readyz` 与 `/metrics` 不经过 Security stage。

use super::transport_limits::{split_response, transport_config};
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed_core::testing::EVENT_LIMIT;
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn get_with_host(addr: SocketAddr, path: &str, host: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("request");
    let mut response = Vec::new();
    let _ = tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut response)).await;
    String::from_utf8_lossy(&response).into_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unlisted_host_reaches_operations_but_not_business_routes() {
    let running = App::new()
        .config(transport_config(&[(
            "security.trusted_hosts",
            json!(["app.example.com"]),
        )]))
        .plugin(SecurityPlugin::new())
        .routes(|router| {
            router.get("/hello", || async { "hello" });
        })
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();
    let listed = get_with_host(addr, "/hello", "app.example.com").await;
    assert_eq!(split_response(&listed).0, 200, "{listed}");
    let denied = get_with_host(addr, "/hello", "evil.example").await;
    let (status, body) = split_response(&denied);
    assert_eq!(status, 400, "{denied}");
    assert!(body.contains("\"http_host_denied\""), "{body}");
    for path in ["/healthz", "/readyz", "/metrics"] {
        let response = get_with_host(addr, path, "evil.example").await;
        assert_eq!(split_response(&response).0, 200, "{path}: {response}");
    }
    let metrics = get_with_host(addr, "/metrics", "evil.example").await;
    assert!(
        metrics.contains("kxed_security_reject_total{reason=\"host\"} 1\n"),
        "{metrics}"
    );
    running.shutdown().await.expect("shutdown");
}
