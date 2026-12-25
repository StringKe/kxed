//! 停机收尾的传输面合同：WebSocket 与业务 TCP 停读后在途 handler 在 `connection_drain` 内收尾，再以 1012 或 FIN 要求重连；UDP 用连接窗口而不是 HTTP 窗口；三个停机计数记在实际发生点。

use crate::net::{Tcp, TcpService, Udp, UdpService, Ws, WsFrame};
use crate::prelude::*;
use futures_util::{SinkExt, StreamExt};
use kxed_core::testing::{EVENT_LIMIT, geometric_midpoint};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::Message;

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

const HTTP_DRAIN: Duration = Duration::from_millis(100);
const CONNECTION_DRAIN: Duration = Duration::from_secs(10);

fn config(drains: &[(&str, &str)]) -> kxed_core::ConfigLoader {
    let mut loader = crate::server::RuntimeConfig::ephemeral().expect("ephemeral config");
    for (key, value) in drains {
        loader = loader.with_override(key, value).expect("override");
    }
    loader
}

#[derive(Clone, Default)]
struct Gate {
    entered: Arc<AtomicBool>,
    released: Arc<AtomicBool>,
}

impl Gate {
    async fn hold(&self) {
        self.entered.store(true, Ordering::Release);
        while !self.released.load(Ordering::Acquire) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn wait_entered(&self) {
        tokio::time::timeout(EVENT_LIMIT, async {
            while !self.entered.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the handler took the slow message");
    }

    fn release(&self) {
        self.released.store(true, Ordering::Release);
    }
}

fn metric(metrics: &str, name: &str, surface: &str) -> u64 {
    let prefix = format!("{name}{{surface=\"{surface}\"}} ");
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| panic!("{prefix} missing"))
}

async fn ws_app(drains: &[(&str, &str)], gate: Gate) -> crate::app::Running {
    crate::App::new()
        .config(config(drains))
        .ws("/slow", move |mut socket: Ws| {
            let gate = gate.clone();
            async move {
                while let Some(frame) = socket.recv().await? {
                    if matches!(&frame, WsFrame::Text(text) if text.as_str() == "slow") {
                        gate.hold().await;
                        socket.send_text("done")?;
                    }
                }
                Ok(())
            }
        })
        .start()
        .await
        .expect("start")
}

async fn ws_connect(running: &crate::app::Running) -> Socket {
    let url = format!("ws://{}/slow", running.http_addr());
    tokio_tungstenite::connect_async(url)
        .await
        .expect("upgrade")
        .0
}

async fn ws_next(socket: &mut Socket) -> Message {
    loop {
        let message = tokio::time::timeout(EVENT_LIMIT, socket.next())
            .await
            .expect("a frame in time")
            .expect("the server closes with a close frame")
            .expect("frame");
        if !matches!(message, Message::Ping(_) | Message::Pong(_)) {
            return message;
        }
    }
}

fn assert_service_restart(message: &Message) {
    match message {
        Message::Close(Some(frame)) => {
            assert_eq!(u16::from(frame.code), 1012, "{frame:?}");
            assert_eq!(frame.reason.as_str(), "service_restart");
        }
        other => panic!("expected a 1012 close, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_websocket_handler_finishes_inside_the_connection_window_then_closes_with_1012() {
    let gate = Gate::default();
    let running = ws_app(&[("server.shutdown.connection_drain", "10s")], gate.clone()).await;
    let runtime = running.runtime().clone();
    let mut slow = ws_connect(&running).await;
    let mut idle = ws_connect(&running).await;
    slow.send(Message::Text("slow".into())).await.expect("send");
    gate.wait_entered().await;

    let stopping = tokio::spawn(running.shutdown());
    assert_service_restart(&ws_next(&mut idle).await);
    gate.release();
    match ws_next(&mut slow).await {
        Message::Text(text) => assert_eq!(text.as_str(), "done"),
        other => panic!("the in-flight reply was lost: {other:?}"),
    }
    assert_service_restart(&ws_next(&mut slow).await);
    stopping.await.expect("join").expect("shutdown");

    let metrics = runtime.render_metrics();
    assert_eq!(metric(&metrics, "kxed_shutdown_redirect_total", "ws"), 2);
    assert_eq!(metric(&metrics, "kxed_shutdown_cancel_total", "ws"), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_websocket_handler_past_the_connection_window_is_cut_with_1012() {
    let gate = Gate::default();
    let running = ws_app(
        &[("server.shutdown.connection_drain", "200ms")],
        gate.clone(),
    )
    .await;
    let runtime = running.runtime().clone();
    let mut slow = ws_connect(&running).await;
    slow.send(Message::Text("slow".into())).await.expect("send");
    gate.wait_entered().await;

    let stopping = tokio::spawn(running.shutdown());
    assert_service_restart(&ws_next(&mut slow).await);
    let _ = stopping.await.expect("join");
    gate.release();

    let metrics = runtime.render_metrics();
    assert_eq!(metric(&metrics, "kxed_shutdown_redirect_total", "ws"), 1);
    assert_eq!(metric(&metrics, "kxed_shutdown_cancel_total", "ws"), 1);
}

async fn read_closed(stream: &mut tokio::net::TcpStream) -> Vec<u8> {
    let mut received = Vec::new();
    tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut received))
        .await
        .expect("the server sends FIN")
        .expect("FIN, not a reset");
    received
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tcp_handler_finishes_inside_the_connection_window_then_sends_fin() {
    let gate = Gate::default();
    let handler_gate = gate.clone();
    let accepted = Arc::new(AtomicUsize::new(0));
    let handler_accepted = Arc::clone(&accepted);
    let running = crate::App::new()
        .config(config(&[("server.shutdown.connection_drain", "10s")]))
        .tcp(
            "main",
            TcpService::new(move |mut socket: Tcp| {
                let gate = handler_gate.clone();
                let accepted = Arc::clone(&handler_accepted);
                async move {
                    accepted.fetch_add(1, Ordering::Release);
                    while let Some(frame) = socket.recv().await? {
                        if frame.as_ref() == b"slow" {
                            gate.hold().await;
                            socket.send_bytes(Bytes::from_static(b"done"))?;
                        }
                    }
                    Ok(())
                }
            }),
        )
        .start()
        .await
        .expect("start");
    let runtime = running.runtime().clone();
    let addr = running.tcp_addr("main").expect("TCP listener");
    let mut slow = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let mut idle = tokio::net::TcpStream::connect(addr).await.expect("connect");
    slow.write_all(b"\x04\x00\x00\x00slow").await.expect("send");
    gate.wait_entered().await;
    tokio::time::timeout(EVENT_LIMIT, async {
        while accepted.load(Ordering::Acquire) < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("both tcp connections accepted before shutdown");

    let stopping = tokio::spawn(running.shutdown());
    assert!(read_closed(&mut idle).await.is_empty());
    gate.release();
    assert_eq!(read_closed(&mut slow).await, b"\x04\x00\x00\x00done");
    stopping.await.expect("join").expect("shutdown");

    let metrics = runtime.render_metrics();
    assert_eq!(metric(&metrics, "kxed_shutdown_redirect_total", "tcp"), 2);
    assert_eq!(metric(&metrics, "kxed_shutdown_cancel_total", "tcp"), 0);
}

/// UDP handler 耗时大于 HTTP drain 窗口但小于连接 drain 窗口时仍可正常回包，验证 UDP 受连接窗口而非 HTTP 窗口约束。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_udp_handler_longer_than_the_http_window_still_replies() {
    let gate = Gate::default();
    let handler_gate = gate.clone();
    let running = crate::App::new()
        .config(config(&[
            ("server.shutdown.http_drain", "100ms"),
            ("server.shutdown.connection_drain", "10s"),
        ]))
        .udp(
            "main",
            UdpService::new(move |packet: Udp| {
                let gate = handler_gate.clone();
                async move {
                    gate.entered.store(true, Ordering::Release);
                    tokio::time::sleep(geometric_midpoint(HTTP_DRAIN, CONNECTION_DRAIN)).await;
                    packet.reply_bytes(Bytes::from_static(b"done"))?;
                    Ok(())
                }
            }),
        )
        .start()
        .await
        .expect("start");
    let runtime = running.runtime().clone();
    let client = tokio::net::UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("bind");
    client
        .send_to(b"slow", running.udp_addr("main").expect("UDP listener"))
        .await
        .expect("send");
    gate.wait_entered().await;

    let stopping = tokio::spawn(running.shutdown());
    let mut reply = [0_u8; 16];
    let (length, _) = tokio::time::timeout(EVENT_LIMIT, client.recv_from(&mut reply))
        .await
        .expect("the reply arrives during shutdown")
        .expect("recv");
    assert_eq!(&reply[..length], b"done");
    stopping.await.expect("join").expect("shutdown");
    assert_eq!(
        metric(
            &runtime.render_metrics(),
            "kxed_shutdown_cancel_total",
            "udp"
        ),
        0
    );
}

/// 摘流段之后撤销准入：新 HTTP 请求得到 503 并计入 reject，摘流段本身业务照常。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_requests_succeed_while_retiring_and_are_rejected_after_admission_stops() {
    let running = crate::App::new()
        .config(config(&[]))
        .http_router(
            kxed_core::http::Router::new().route("/work", kxed_core::http::get(|| async { "ok" })),
        )
        .start()
        .await
        .expect("start");
    let runtime = running.runtime().clone();
    let client = reqwest::Client::new();
    let url = |path: &str| format!("http://{}{path}", running.http_addr());

    runtime.begin_retiring();
    let ready = client.get(url("/readyz")).send().await.expect("readyz");
    assert_eq!(ready.status(), 503);
    assert!(ready.text().await.expect("body").contains("draining"));
    let work = client.get(url("/work")).send().await.expect("work");
    assert_eq!(work.status(), 200);

    runtime.stop_admission();
    let refused = client.get(url("/work")).send().await.expect("work");
    assert_eq!(refused.status(), 503);
    assert_eq!(
        metric(
            &runtime.render_metrics(),
            "kxed_shutdown_reject_total",
            "http"
        ),
        1
    );
    running.shutdown().await.expect("shutdown");
}
