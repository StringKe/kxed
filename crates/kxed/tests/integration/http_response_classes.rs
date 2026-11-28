//! HTTP handler 的 `Err` 不另写日志，依赖故障期间的 5xx 比例由按状态类计数的指标暴露。

use kxed::prelude::*;
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn get(addr: SocketAddr, path: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("HTTP request");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .await
        .expect("HTTP response");
    response
}

fn responses(metrics: &str, class: &str) -> u64 {
    let prefix = format!("kxed_http_responses_total{{class=\"{class}\"}} ");
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(&prefix)?.trim().parse().ok())
        .unwrap_or_else(|| panic!("{prefix}is not exported"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn handler_errors_are_counted_by_status_class() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/dependency", || async {
                Err::<&'static str, _>(AppErr::internal("database connection reset"))
            });
            router.get("/missing", || async {
                let status = kxed::axum::http::StatusCode::NOT_FOUND;
                Err::<&'static str, _>(AppErr::new(status, "missing"))
            });
            router.get("/alive", || async { "alive" });
        })
        .start()
        .await
        .expect("start");
    let failed = get(running.http, "/dependency").await;
    get(running.http, "/dependency").await;
    get(running.http, "/missing").await;
    get(running.http, "/alive").await;
    let metrics = get(running.http, "/metrics").await;
    running.shutdown().await.expect("shutdown");

    assert!(failed.starts_with("HTTP/1.1 500"), "{failed:?}");
    assert!(
        failed.contains(r#""message":"internal error""#),
        "{failed:?}"
    );
    assert!(!failed.contains("database"), "{failed:?}");
    assert_eq!(responses(&metrics, "5xx"), 2);
    assert_eq!(responses(&metrics, "4xx"), 1);
    assert_eq!(responses(&metrics, "2xx"), 1);
}
