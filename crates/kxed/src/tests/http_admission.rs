use super::http_shutdown::{http_shutdown_runtime, read_until, serve_probe_http};
use super::*;

static WS_PIPELINE_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[tokio::test]
async fn shutdown_closes_http_request_admission() {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = NodeCapabilities::PUBLIC_CONNECTIONS;
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    drop(
        runtime
            .try_admit_http_request()
            .expect("request admission before shutdown"),
    );

    runtime.begin_shutdown();
    assert!(matches!(
        runtime.try_admit_http_request(),
        Err(Reject::Closed)
    ));
    assert!(runtime
        .render_metrics()
        .contains("kxed_http_request_admission_reject_total{reason=\"closed\"} 1"));
    drop(
        runtime
            .try_admit_http_operations()
            .expect("operations remain available during graceful shutdown"),
    );
    runtime.shutdown().await.expect("shutdown");
    assert!(matches!(
        runtime.try_admit_http_operations(),
        Err(Reject::Closed)
    ));
}

#[tokio::test]
async fn http_operations_admission_has_independent_capacity() {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = NodeCapabilities::PUBLIC_CONNECTIONS;
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let permits = (0..HTTP_OPERATIONS_CAPACITY)
        .map(|_| {
            runtime
                .try_admit_http_operations()
                .expect("operations capacity")
        })
        .collect::<Vec<_>>();
    assert!(matches!(
        runtime.try_admit_http_operations(),
        Err(Reject::Busy)
    ));
    drop(
        runtime
            .try_admit_http_request()
            .expect("business capacity is independent"),
    );
    let metrics = runtime.render_metrics();
    assert!(metrics.contains("kxed_http_operations_in_flight 64"));
    assert!(metrics.contains("kxed_http_operations_admission_reject_total{reason=\"busy\"} 1"));

    drop(permits);
    runtime.shutdown().await.expect("shutdown");
}

async fn send_ws_route_get(addr: SocketAddr, upgrade: &str) -> String {
    let mut client = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET /ws HTTP/1.1\r\nHost: {addr}\r\n{upgrade}\r\n");
    tokio::io::AsyncWriteExt::write_all(&mut client, request.as_bytes())
        .await
        .expect("request");
    read_until(&mut client, "\r\n\r\n").await
}

/// 连接槽满时 upgrade 注定被拒，不能先跑用户 pipeline（Session/Auth 的认证存储往返）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_websocket_upgrade_without_a_free_connection_slot_skips_the_user_pipeline() {
    let runtime = http_shutdown_runtime().await;
    let mut routes = Router::new();
    routes.ws("/ws", |_ws, _ctx| async { Ok::<(), AppErr>(()) });
    let router = mount_ws_routes(AxumRouter::new(), &routes.ws, runtime.clone()).layer(
        axum::middleware::from_fn(
            |request: axum::extract::Request, next: axum::middleware::Next| async move {
                WS_PIPELINE_CALLS.fetch_add(1, Ordering::Release);
                next.run(request).await
            },
        ),
    );
    let addr = serve_probe_http(&runtime, router).await;
    let permits = runtime
        .connection_slots
        .clone()
        .try_acquire_many_owned(runtime.connection_capacity as u32)
        .expect("reserve every connection slot");

    let upgrade = send_ws_route_get(
        addr,
        "Connection: upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n",
    )
    .await;
    assert!(upgrade.starts_with("HTTP/1.1 503"), "{upgrade}");
    assert_eq!(WS_PIPELINE_CALLS.load(Ordering::Acquire), 0);
    assert!(runtime.render_metrics().contains(
        "kxed_connection_admission_reject_total{protocol=\"websocket\",reason=\"busy\"} 1"
    ));

    let plain = send_ws_route_get(addr, "").await;
    assert!(plain.starts_with("HTTP/1.1 426"), "{plain}");
    assert_eq!(WS_PIPELINE_CALLS.load(Ordering::Acquire), 1);

    drop(permits);
    runtime.shutdown().await.expect("shutdown");
}
