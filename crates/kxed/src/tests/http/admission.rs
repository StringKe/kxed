use super::shutdown::{http_shutdown_runtime, read_until, serve_http_as, serve_probe_http};
use super::*;

static WS_PIPELINE_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[tokio::test]
async fn shutdown_closes_http_request_admission() {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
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
    assert!(
        runtime
            .render_metrics()
            .contains("kxed_http_request_admission_reject_total{reason=\"closed\"} 1")
    );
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
    config.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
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
    assert!(metrics.contains("kxed_http_operation_in_flight 64"));
    assert!(metrics.contains("kxed_http_operation_admission_reject_total{reason=\"busy\"} 1"));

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
    routes.ws("/ws", |_ws| async { Ok::<(), AppErr>(()) });
    let router = mount_ws_routes(AxumRouter::new(), &routes.ws, runtime.clone()).layer(
        kxed_core::http::middleware::from_fn(
            |request: kxed_core::http::Request, next: kxed_core::http::middleware::Next| async move {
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

const UPGRADE: &str = "Connection: upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_route_with_protocols_echoes_the_negotiated_subprotocol_to_client_and_handler() {
    let runtime = http_shutdown_runtime().await;
    let (seen, mut negotiated) = tokio::sync::mpsc::unbounded_channel();
    let mut routes = Router::new();
    routes.ws_with_protocols("/ws", &["graphql-transport-ws"], move |ws| {
        let _ = seen.send(ws.protocol().map(str::to_string));
        async { Ok::<(), AppErr>(()) }
    });
    let addr = serve_probe_http(
        &runtime,
        mount_ws_routes(AxumRouter::new(), &routes.ws, runtime.clone()),
    )
    .await;

    let response = send_ws_route_get(
        addr,
        &format!("{UPGRADE}Sec-WebSocket-Protocol: graphql-ws, graphql-transport-ws\r\n"),
    )
    .await;
    assert!(response.starts_with("HTTP/1.1 101"), "{response}");
    assert!(
        response
            .to_ascii_lowercase()
            .contains("sec-websocket-protocol: graphql-transport-ws"),
        "{response}"
    );
    let handler_saw = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, negotiated.recv())
        .await
        .expect("handler runs");
    assert_eq!(
        handler_saw.flatten().as_deref(),
        Some("graphql-transport-ws")
    );

    let unmatched =
        send_ws_route_get(addr, &format!("{UPGRADE}Sec-WebSocket-Protocol: mqtt\r\n")).await;
    assert!(unmatched.starts_with("HTTP/1.1 101"), "{unmatched}");
    assert!(
        !unmatched
            .to_ascii_lowercase()
            .contains("sec-websocket-protocol"),
        "{unmatched}"
    );
    let handler_saw = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, negotiated.recv())
        .await
        .expect("handler runs");
    assert_eq!(handler_saw.flatten(), None);
    runtime.shutdown().await.expect("shutdown");
}

/// 经 `http_router` 自带 `WsUpgrade` 的路由不走框架 upgrade：升级后的连接不占连接槽，只有槽位全满时请求入口的预判仍按 503 拒绝它。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_native_http_upgrade_holds_no_connection_slot() {
    let runtime = http_shutdown_runtime().await;
    let (upgraded_tx, upgraded_rx) = tokio::sync::oneshot::channel();
    let upgraded_tx = Arc::new(std::sync::Mutex::new(Some(upgraded_tx)));
    let native = AxumRouter::new().route(
        "/ws",
        kxed_core::http::get(move |upgrade: kxed_core::http::ws::WsUpgrade| {
            let upgraded_tx = upgraded_tx.clone();
            async move {
                upgrade.on_upgrade(move |mut socket| async move {
                    if let Some(tx) = upgraded_tx.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                    while socket.recv().await.is_some() {}
                })
            }
        }),
    );
    let addr = serve_probe_http(&runtime, native).await;
    let (client, response) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws"))
        .await
        .expect("native websocket upgrade succeeds");
    assert_eq!(
        response.status(),
        kxed_core::http::StatusCode::SWITCHING_PROTOCOLS
    );
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, upgraded_rx)
        .await
        .expect("on_upgrade callback started")
        .expect("on_upgrade signal delivered");
    assert!(
        runtime
            .render_metrics()
            .contains("kxed_connection_in_flight 0")
    );

    let permits = runtime
        .connection_slots
        .clone()
        .try_acquire_many_owned(runtime.connection_capacity as u32)
        .expect("the open native upgrade left every slot free");
    let refused = send_ws_route_get(addr, UPGRADE).await;
    assert!(refused.starts_with("HTTP/1.1 503"), "{refused}");
    drop(permits);
    drop(client);
    runtime.shutdown().await.expect("shutdown");
}

async fn operations_get(addr: SocketAddr, path: &str) -> String {
    let mut client = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    tokio::io::AsyncWriteExt::write_all(&mut client, request.as_bytes())
        .await
        .expect("request");
    read_until(&mut client, "\r\n\r\n").await
}

async fn serve_operations(runtime: &Arc<Runtime>) -> SocketAddr {
    let router = AxumRouter::new()
        .route("/stat", kxed_core::http::get(|| async { "stat" }))
        .route("/inspect/requests", kxed_core::http::get(|| async { "[]" }))
        .route("/readyz", kxed_core::http::get(|| async { "ready" }));
    serve_http_as(runtime, router, crate::server::HttpListener::Operations).await
}

/// 运维端口上探针以外的路径与 `/metrics` 共用 scrape 通道：运维快照占满它时再来的请求被拒，留给探针的名额仍在，`/readyz` 照常回答。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn operations_requests_cannot_take_the_slots_reserved_for_probes() {
    let runtime = http_shutdown_runtime().await;
    let addr = serve_operations(&runtime).await;
    let mut snapshots = Vec::new();
    while let Ok(snapshot) = runtime.try_admit_metrics_scrape() {
        snapshots.push(snapshot);
    }
    assert!(snapshots.len() < HTTP_OPERATIONS_CAPACITY);

    for path in ["/stat", "/inspect/requests"] {
        let refused = operations_get(addr, path).await;
        assert!(refused.starts_with("HTTP/1.1 503"), "{path}: {refused}");
    }
    let ready = operations_get(addr, "/readyz").await;
    assert!(ready.starts_with("HTTP/1.1 200"), "{ready}");

    drop(snapshots);
    for path in ["/stat", "/inspect/requests"] {
        let served = operations_get(addr, path).await;
        assert!(served.starts_with("HTTP/1.1 200"), "{path}: {served}");
    }
    runtime.shutdown().await.expect("shutdown");
}

/// drain 期间业务端口拒绝新请求，独立运维端口上的全部路径仍经运维准入正常响应。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn operations_paths_answer_during_drain() {
    let runtime = http_shutdown_runtime().await;
    let operations = serve_operations(&runtime).await;
    let inspect =
        || AxumRouter::new().route("/inspect/requests", kxed_core::http::get(|| async { "[]" }));
    let business = serve_probe_http(&runtime, inspect()).await;
    runtime.ready.store(false, Ordering::Release);

    let refused = operations_get(business, "/inspect/requests").await;
    assert!(refused.starts_with("HTTP/1.1 503"), "{refused}");
    for path in ["/stat", "/inspect/requests", "/readyz"] {
        let served = operations_get(operations, path).await;
        assert!(served.starts_with("HTTP/1.1 200"), "{path}: {served}");
    }
    runtime.shutdown().await.expect("shutdown");
}

/// 经生产 `drive.rs` 驱动的 `WsUpgrade::on_upgrade`：支持双向收发（含超过 64 KiB 的默认大消息）、
/// 分别遵守 `with_max_frame_size` 与 `with_max_message_size`，并在对端关闭后发送错误保留 `is_peer_departure()` 分类。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_ws_upgrade_exchanges_messages_and_enforces_limits_through_drive() {
    use futures_util::{SinkExt, StreamExt};
    use kxed_core::http::ws::{WsError, WsMessage, WsUpgrade};
    use tokio_tungstenite::tungstenite::Message;

    let runtime = http_shutdown_runtime().await;
    let (frame_limit_tx, frame_limit_rx) = tokio::sync::oneshot::channel::<bool>();
    let frame_limit_tx = Arc::new(std::sync::Mutex::new(Some(frame_limit_tx)));
    let (message_limit_tx, message_limit_rx) = tokio::sync::oneshot::channel::<bool>();
    let message_limit_tx = Arc::new(std::sync::Mutex::new(Some(message_limit_tx)));
    let (send_err_tx, send_err_rx) = tokio::sync::oneshot::channel::<bool>();
    let send_err_tx = Arc::new(std::sync::Mutex::new(Some(send_err_tx)));

    let native = AxumRouter::new()
        .route(
            "/ws-echo",
            kxed_core::http::get(|upgrade: WsUpgrade| async move {
                upgrade.on_upgrade(|mut socket| async move {
                    while let Some(Ok(msg)) = socket.recv().await {
                        if matches!(msg, WsMessage::Close(_)) {
                            break;
                        }
                        if socket.send(msg).await.is_err() {
                            break;
                        }
                    }
                })
            }),
        )
        .route(
            "/ws-max-frame",
            kxed_core::http::get(move |upgrade: WsUpgrade| {
                let frame_limit_tx = frame_limit_tx.clone();
                async move {
                    upgrade
                        .with_max_frame_size(128)
                        .with_max_message_size(1024)
                        .on_upgrade(move |mut socket| async move {
                            let is_capacity =
                                matches!(socket.recv().await, Some(Err(WsError::Capacity(_))));
                            if let Some(tx) = frame_limit_tx.lock().unwrap().take() {
                                let _ = tx.send(is_capacity);
                            }
                        })
                }
            }),
        )
        .route(
            "/ws-max-message",
            kxed_core::http::get(move |upgrade: WsUpgrade| {
                let message_limit_tx = message_limit_tx.clone();
                async move {
                    upgrade
                        .with_max_frame_size(1024)
                        .with_max_message_size(256)
                        .on_upgrade(move |mut socket| async move {
                            let is_capacity =
                                matches!(socket.recv().await, Some(Err(WsError::Capacity(_))));
                            if let Some(tx) = message_limit_tx.lock().unwrap().take() {
                                let _ = tx.send(is_capacity);
                            }
                        })
                }
            }),
        )
        .route(
            "/ws-depart",
            kxed_core::http::get(move |upgrade: WsUpgrade| {
                let send_err_tx = send_err_tx.clone();
                async move {
                    upgrade.on_upgrade(move |mut socket| async move {
                        while let Some(Ok(_)) = socket.recv().await {}
                        let is_departure =
                            match socket.send(WsMessage::Text("after-close".into())).await {
                                Err(err) => err.is_peer_departure(),
                                Ok(()) => false,
                            };
                        if let Some(tx) = send_err_tx.lock().unwrap().take() {
                            let _ = tx.send(is_departure);
                        }
                    })
                }
            }),
        );
    let addr = serve_probe_http(&runtime, native).await;

    let (mut echo, resp) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws-echo"))
        .await
        .expect("connect /ws-echo");
    assert_eq!(
        resp.status(),
        kxed_core::http::StatusCode::SWITCHING_PROTOCOLS
    );
    echo.send(Message::Text("hello-drive".into()))
        .await
        .expect("send text");
    assert_eq!(
        echo.next().await.expect("reply").expect("ok"),
        Message::Text("hello-drive".into())
    );
    let large = vec![0x5au8; 80 * 1024];
    echo.send(Message::Binary(large.clone().into()))
        .await
        .expect("send 80KiB binary");
    assert_eq!(
        echo.next().await.expect("large reply").expect("ok"),
        Message::Binary(large.into())
    );
    let _ = echo.close(None).await;

    let (mut max_frame, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws-max-frame"))
        .await
        .expect("connect /ws-max-frame");
    let _ = max_frame
        .send(Message::Binary(vec![0x11u8; 256].into()))
        .await;
    assert!(
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, frame_limit_rx)
            .await
            .expect("frame limit error delivered")
            .expect("channel ok"),
        "with_max_frame_size(128) with 1024B message limit must reject a 256-byte frame with WsError::Capacity"
    );
    drop(max_frame);

    let (mut max_message, _) =
        tokio_tungstenite::connect_async(format!("ws://{addr}/ws-max-message"))
            .await
            .expect("connect /ws-max-message");
    let _ = max_message
        .send(Message::Binary(vec![0x22u8; 300].into()))
        .await;
    assert!(
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, message_limit_rx)
            .await
            .expect("message limit error delivered")
            .expect("channel ok"),
        "with_max_message_size(256) with 1024B frame limit must reject a 300-byte message with WsError::Capacity"
    );
    drop(max_message);

    let (mut depart, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws-depart"))
        .await
        .expect("connect /ws-depart");
    let _ = depart.close(None).await;
    drop(depart);
    assert!(
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, send_err_rx)
            .await
            .expect("departure error delivered")
            .expect("channel ok"),
        "sending after peer close must preserve WsError::is_peer_departure()"
    );

    runtime.shutdown().await.expect("shutdown");
}

/// 伴生跳转端口经 `bound_operations` 保护：超过 4 KiB 的请求体返回 413，超时请求返回 408。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn redirect_listener_bound_operations_rejects_oversized_body_and_times_out() {
    let runtime = http_shutdown_runtime().await;

    #[cfg(any(feature = "tls", feature = "tls-ring"))]
    let redirect = crate::protocol::tls::redirect_router(
        443,
        crate::protocol::tls::AcmeChallengeStore::default(),
        crate::protocol::tls::RedirectHostAllowlist::from_entries(["example.com"]),
    );
    #[cfg(not(any(feature = "tls", feature = "tls-ring")))]
    let redirect = AxumRouter::new().fallback(|_req: kxed_core::http::Request| async {
        kxed_core::http::StatusCode::BAD_REQUEST
    });

    let bounded_redirect = crate::assembly::transport::bound_operations(redirect);
    let redirect_addr = serve_http_as(
        &runtime,
        bounded_redirect,
        crate::server::HttpListener::Business,
    )
    .await;

    let mut oversized_client = tokio::net::TcpStream::connect(redirect_addr)
        .await
        .expect("connect redirect listener");
    let oversized_body = vec![b'a'; 5 * 1024];
    let header = format!(
        "POST / HTTP/1.1\r\nHost: example.com\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        oversized_body.len()
    );
    tokio::io::AsyncWriteExt::write_all(&mut oversized_client, header.as_bytes())
        .await
        .expect("write oversized header");
    let _ = tokio::io::AsyncWriteExt::write_all(&mut oversized_client, &oversized_body).await;
    let oversized_resp = read_until(&mut oversized_client, "\r\n\r\n").await;
    assert!(
        oversized_resp.starts_with("HTTP/1.1 413"),
        "redirect listener must reject >4 KiB request body with 413, got: {oversized_resp}"
    );

    let slow_redirect = AxumRouter::new().fallback(|_req: kxed_core::http::Request| async {
        std::future::pending::<kxed_core::http::Response>().await
    });
    let bounded_slow = crate::assembly::transport::bound_operations_with_timeout(
        slow_redirect,
        Duration::from_millis(80),
    );
    let slow_addr = serve_http_as(
        &runtime,
        bounded_slow,
        crate::server::HttpListener::Business,
    )
    .await;

    let mut slow_client = tokio::net::TcpStream::connect(slow_addr)
        .await
        .expect("connect slow redirect listener");
    tokio::io::AsyncWriteExt::write_all(
        &mut slow_client,
        b"GET /slow HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n",
    )
    .await
    .expect("write slow request");
    let timeout_resp = read_until(&mut slow_client, "\r\n\r\n").await;
    assert!(
        timeout_resp.starts_with("HTTP/1.1 408"),
        "redirect listener must return 408 on timeout, got: {timeout_resp}"
    );

    runtime.shutdown().await.expect("shutdown");
}
