use super::http_shutdown::{http_shutdown_runtime, read_until, serve_probe_http};
use super::*;

static UPGRADED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// 模拟 WebSocket task：升级后的 IO 挂在 child task 上，等 HTTP drain 收敛后才写出告别帧并释放，从不读到对端 EOF。
fn upgrade_router(runtime: Arc<Runtime>) -> AxumRouter {
    AxumRouter::new().route(
        "/upgrade",
        axum::routing::get(move |mut request: axum::extract::Request| {
            let runtime = runtime.clone();
            async move {
                let upgrade = hyper::upgrade::on(&mut request);
                let mut shutdown = runtime.shutdown_tx.subscribe();
                let drained = runtime.clone();
                let tracked = runtime.track_child_task(
                    async move {
                        let Ok(upgraded) = upgrade.await else {
                            return;
                        };
                        let mut io = hyper_util::rt::TokioIo::new(upgraded);
                        UPGRADED.fetch_add(1, Ordering::Release);
                        let _ = shutdown.wait_for(|stopping| *stopping).await;
                        while !(drained.http_connections.is_closed()
                            && drained.http_connections.is_empty()
                            && drained.http_lingers.is_empty())
                        {
                            tokio::time::sleep(Duration::from_millis(1)).await;
                        }
                        let _ = tokio::io::AsyncWriteExt::write_all(&mut io, b"bye").await;
                    },
                    "websocket",
                    "upgrade-probe",
                );
                assert!(tracked, "the upgraded connection task is admitted");
                axum::response::Response::builder()
                    .status(axum::http::StatusCode::SWITCHING_PROTOCOLS)
                    .header("connection", "upgrade")
                    .header("upgrade", "probe")
                    .body(axum::body::Body::empty())
                    .expect("upgrade response")
            }
        }),
    )
}

/// 升级连接在 HTTP drain 收敛之后才随 child task 释放 IO；此时落进 tracker 的收尾 task
/// 也必须在停机返回前被取消并退出，不能在对端不回 FIN 时再占 socket 1s。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_upgraded_connection_releases_its_lingering_close_before_shutdown_returns() {
    let runtime = http_shutdown_runtime().await;
    let addr = serve_probe_http(&runtime, upgrade_router(runtime.clone())).await;
    let mut client = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!(
        "GET /upgrade HTTP/1.1\r\nHost: {addr}\r\nConnection: upgrade\r\nUpgrade: probe\r\n\r\n"
    );
    tokio::io::AsyncWriteExt::write_all(&mut client, request.as_bytes())
        .await
        .expect("upgrade request");
    let response = read_until(&mut client, "\r\n\r\n").await;
    assert!(response.starts_with("HTTP/1.1 101"), "{response}");
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while UPGRADED.load(Ordering::Acquire) < 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the connection was upgraded");

    runtime.begin_shutdown();
    let started = Instant::now();
    let deadline = Instant::now() + kxed_core::testing::UNTESTED_DEADLINE;
    runtime.stop_tasks(deadline, deadline).await;

    assert!(
        runtime.http_lingers.is_empty(),
        "no lingering close may outlive the shutdown drain"
    );
    // 真实时钟：取消路径远短于 linger 窗口，上界取窗口本身，负载高的机器上也不误报。
    assert!(
        started.elapsed() < crate::protocol::LINGER_TIME,
        "cancellation must end the lingering read instead of waiting out its window"
    );
    let farewell = read_until(&mut client, "bye").await;
    assert!(farewell.contains("bye"));
    runtime
        .shutdown()
        .await
        .expect("a finished upgraded connection is not a shutdown error");
    drop(client);
}
