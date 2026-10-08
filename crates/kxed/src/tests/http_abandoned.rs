use super::http_shutdown::{http_shutdown_runtime, serve_probe_http};
use super::*;

struct PanicsOnDrop;

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        panic!("handler state with business data");
    }
}

/// handler 进入后挂起，客户端随即以 RST 断开，hyper 在响应产生前丢弃请求 future。
async fn abandon_pending_request(runtime: &Arc<Runtime>, panic_on_drop: bool) {
    let (entered, mut observed) = tokio::sync::mpsc::unbounded_channel::<()>();
    let router = AxumRouter::new().route(
        "/pending",
        axum::routing::get(move || {
            let entered = entered.clone();
            async move {
                let _state = if panic_on_drop {
                    Some(PanicsOnDrop)
                } else {
                    None
                };
                let _ = entered.send(());
                std::future::pending::<&'static str>().await
            }
        }),
    );
    let addr = serve_probe_http(runtime, router).await;
    let mut client = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET /pending HTTP/1.1\r\nHost: {addr}\r\n\r\n");
    tokio::io::AsyncWriteExt::write_all(&mut client, request.as_bytes())
        .await
        .expect("request");
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, observed.recv())
        .await
        .expect("handler entered")
        .expect("handler entered");
    client.set_zero_linger().expect("zero linger");
    drop(client);
}

async fn wait_for_metrics_line(runtime: &Arc<Runtime>, line: &str) {
    let found = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !runtime.render_metrics().contains(line) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(found.is_ok(), "metrics never contained {line}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_request_abandoned_by_its_client_is_counted_outside_the_status_classes() {
    let runtime = http_shutdown_runtime().await;
    abandon_pending_request(&runtime, false).await;
    wait_for_metrics_line(
        &runtime,
        "kxed_http_requests_abandoned_total{reason=\"client_gone\"} 1\n",
    )
    .await;
    let metrics = runtime.render_metrics();
    assert!(metrics.contains("kxed_http_requests_abandoned_total{reason=\"shutdown_abort\"} 0\n"));
    assert!(metrics.contains("kxed_http_responses_total{class=\"5xx\"} 0\n"));
    assert!(metrics.contains("kxed_handler_panic_total 0\n"));
    runtime.shutdown().await.expect("shutdown");
}

/// 被丢弃的 handler future 析构用户状态时 panic：计入 handler panic，不穿出 hyper。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_panic_while_dropping_an_abandoned_handler_is_counted() {
    let runtime = http_shutdown_runtime().await;
    abandon_pending_request(&runtime, true).await;
    wait_for_metrics_line(
        &runtime,
        "kxed_http_requests_abandoned_total{reason=\"client_gone\"} 1\n",
    )
    .await;
    wait_for_metrics_line(&runtime, "kxed_handler_panic_total 1\n").await;
    runtime.shutdown().await.expect("shutdown");
}
