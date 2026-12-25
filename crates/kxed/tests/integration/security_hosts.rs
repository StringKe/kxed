//! `security.trusted_hosts` 与 `security.https_redirect` 仅作用于业务路由：同端口的 `/healthz`、`/readyz` 与 `/metrics` 绕过 Security 层；进程内已终止 TLS 的请求不触发重定向。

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn https_redirect_moves_business_routes_and_leaves_operations_alone() {
    let running = App::new()
        .config(transport_config(&[
            ("security.https_redirect.enabled", json!(true)),
            ("security.trusted_hosts", json!(["app.example.com"])),
        ]))
        .plugin(SecurityPlugin::new())
        .routes(|router| {
            router.get("/hello", || async { "hello" });
        })
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();
    let moved = get_with_host(addr, "/hello?x=1", "app.example.com:8080").await;
    assert_eq!(split_response(&moved).0, 308, "{moved}");
    assert!(
        moved
            .to_ascii_lowercase()
            .contains("location: https://app.example.com/hello?x=1\r\n"),
        "{moved}"
    );
    for path in ["/healthz", "/readyz", "/metrics"] {
        let response = get_with_host(addr, path, "app.example.com").await;
        assert_eq!(split_response(&response).0, 200, "{path}: {response}");
    }
    running.shutdown().await.expect("shutdown");
}

#[cfg(feature = "tls")]
#[tokio::test]
async fn https_redirect_serves_requests_that_arrive_over_in_process_tls() {
    use super::tls_support::{CertFiles, https_client, identity, tls_config};
    let id = identity();
    let files = CertFiles::new(&id);
    let running = App::new()
        .config(
            tls_config(&files, &[("security.https_redirect.enabled", "true")])
                .with_override("security.trusted_hosts", json!(["localhost"]))
                .expect("override trusted_hosts"),
        )
        .plugin(SecurityPlugin::new())
        .routes(|router| {
            router.get("/hello", || async { "world" });
        })
        .start()
        .await
        .expect("start");
    let url = format!("https://localhost:{}/hello", running.http_addr().port());
    let response = https_client(&[&id], &[b"http/1.1"])
        .get(url)
        .send()
        .await
        .expect("HTTPS request");
    let status = response.status();
    running.shutdown().await.expect("shutdown");
    assert_eq!(status, 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_path_gets_security_headers_rate_limit_429_and_maintenance_503() {
    use kxed::maintenance::Maintenance;
    use kxed::task::TaskService;

    let running = App::new()
        .config(transport_config(&[
            ("security.rate_limit.requests_per_second", json!(1)),
            ("security.rate_limit.burst", json!(1)),
        ]))
        .plugin(SecurityPlugin::new())
        .routes(|router| {
            router.get("/hello", || async { "hello" });
        })
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();

    let first = get_with_host(addr, "/does-not-exist", "127.0.0.1").await;
    assert_eq!(split_response(&first).0, 404, "{first}");
    assert!(
        first
            .to_ascii_lowercase()
            .contains("x-content-type-options: nosniff"),
        "unknown path 404 must still carry security headers: {first}"
    );

    let limited = get_with_host(addr, "/does-not-exist", "127.0.0.1").await;
    assert_eq!(split_response(&limited).0, 429, "{limited}");
    assert!(
        limited
            .to_ascii_lowercase()
            .contains("x-content-type-options: nosniff"),
        "rate-limited 429 must still carry security headers: {limited}"
    );

    let tasks = running.state::<TaskService>().expect("TaskService");
    tasks
        .set_maintenance(Some(Maintenance::new()))
        .await
        .expect("enter maintenance");
    let deadline = tokio::time::Instant::now() + EVENT_LIMIT;
    loop {
        let response = get_with_host(addr, "/does-not-exist", "127.0.0.1").await;
        if split_response(&response).0 == 503 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "maintenance mode did not return 503 for unknown path within EVENT_LIMIT: {response}"
        );
        tokio::task::yield_now().await;
    }

    running.shutdown().await.expect("shutdown");
}
