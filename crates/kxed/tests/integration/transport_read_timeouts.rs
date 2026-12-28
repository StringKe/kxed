//! 业务 TCP 的首帧与读空闲期限、WebSocket 的读空闲期限与固定节奏 Ping。

use crate::transport_limits::{metric, transport_config};
use futures_util::StreamExt;
use kxed::app::Running;
use kxed::net::{Tcp, TcpService, Ws};
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed_core::testing::{EVENT_LIMIT, geometric_midpoint};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

/// 观察窗口跨过三个 1s 读空闲期限，只推送的连接在窗口内必须一直开着。
const PAST_READ_IDLE: Duration = Duration::from_secs(3);
/// 1s 首帧期限的复查窗口是 100ms，细流间隔短于它：开始读时已过期若仍复查，每个残帧都会让期限再顺延一个窗口。
const TRICKLE_FIRST_FRAME: Duration = Duration::from_secs(1);
const TRICKLE_INTERVAL: Duration = Duration::from_millis(40);

pub(crate) async fn echo_tcp(mut socket: Tcp) -> Result<(), AppErr> {
    while let Some(frame) = socket.recv().await? {
        socket.send_bytes(frame)?;
    }
    Ok(())
}

async fn push_tcp(socket: Tcp) -> Result<(), AppErr> {
    loop {
        socket.send_bytes(Bytes::from_static(b"tick"))?;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn eof_within(stream: &mut (impl AsyncRead + Unpin), limit: Duration) -> Duration {
    let started = Instant::now();
    let mut buffer = [0_u8; 64];
    loop {
        let read = tokio::time::timeout(limit, stream.read(&mut buffer))
            .await
            .expect("server closed the connection in time");
        if matches!(read, Ok(0) | Err(_)) {
            return started.elapsed();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tcp_deadlines_close_silent_peers_but_not_push_only_handlers() {
    let running = App::new()
        .config(transport_config(&[
            ("server.tcp.first_frame_timeout", json!("200ms")),
            ("server.tcp.read_idle_timeout", json!("1s")),
        ]))
        .tcp("main", TcpService::new(echo_tcp))
        .start()
        .await
        .expect("start");
    let tcp = running.tcp_addr("main").expect("TCP listener");

    let mut silent = tokio::net::TcpStream::connect(tcp).await.unwrap();
    eof_within(&mut silent, EVENT_LIMIT).await;
    let first_frame = "kxed_connection_read_timeout_total{protocol=\"tcp\",reason=\"first_frame\"}";
    assert_eq!(metric(running.http, first_frame).await, 1);

    let mut quiet = tokio::net::TcpStream::connect(tcp).await.unwrap();
    quiet.write_all(&[1, 0, 0, 0, b'x']).await.unwrap();
    let mut echoed = [0_u8; 5];
    quiet.read_exact(&mut echoed).await.unwrap();
    let elapsed = eof_within(&mut quiet, EVENT_LIMIT).await;
    assert!(
        elapsed >= Duration::from_millis(900),
        "closed after {elapsed:?}"
    );
    let read_idle = "kxed_connection_read_timeout_total{protocol=\"tcp\",reason=\"read_idle\"}";
    assert_eq!(metric(running.http, read_idle).await, 1);
    running.shutdown().await.expect("shutdown");
}

/// 首帧声明 65535 字节、之后每次只送 1 字节：残帧不顺延首帧期限，连接在期限加复查窗口后关闭。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_trickling_peer_cannot_extend_the_first_frame_deadline() {
    let running = App::new()
        .config(transport_config(&[(
            "server.tcp.first_frame_timeout",
            json!("1s"),
        )]))
        .tcp("main", TcpService::new(echo_tcp))
        .start()
        .await
        .expect("start");
    let stream = tokio::net::TcpStream::connect(running.tcp_addr("main").unwrap())
        .await
        .unwrap();
    let (mut reader, mut writer) = stream.into_split();
    let trickle = tokio::spawn(async move {
        if writer.write_all(&[0xFF, 0xFF, 0, 0]).await.is_err() {
            return;
        }
        let mut tick = tokio::time::interval(TRICKLE_INTERVAL);
        loop {
            tick.tick().await;
            if writer.write_all(b"x").await.is_err() {
                return;
            }
        }
    });

    let elapsed = eof_within(&mut reader, EVENT_LIMIT).await;
    trickle.abort();
    assert!(
        elapsed
            < geometric_midpoint(
                TRICKLE_FIRST_FRAME + kxed_core::READ_DEADLINE_RECHECK,
                EVENT_LIMIT
            ),
        "a trickling peer held the first frame open for {elapsed:?}"
    );
    let first_frame = "kxed_connection_read_timeout_total{protocol=\"tcp\",reason=\"first_frame\"}";
    assert_eq!(metric(running.http, first_frame).await, 1);
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_push_only_tcp_handler_is_not_bound_by_read_deadlines() {
    let running = App::new()
        .config(transport_config(&[
            ("server.tcp.first_frame_timeout", json!("200ms")),
            ("server.tcp.read_idle_timeout", json!("1s")),
        ]))
        .tcp("main", TcpService::new(push_tcp))
        .start()
        .await
        .expect("start");
    let mut stream = tokio::net::TcpStream::connect(running.tcp_addr("main").unwrap())
        .await
        .unwrap();
    let deadline = Instant::now() + PAST_READ_IDLE;
    let mut buffer = [0_u8; 64];
    while Instant::now() < deadline {
        let read = tokio::time::timeout(EVENT_LIMIT, stream.read(&mut buffer))
            .await
            .expect("frames keep arriving")
            .expect("read");
        assert!(read > 0, "a push-only connection stays open");
    }
    running.shutdown().await.expect("shutdown");
}

async fn hold_ws(mut socket: Ws) -> Result<(), AppErr> {
    while socket.recv().await?.is_some() {}
    Ok(())
}

async fn push_ws(socket: Ws) -> Result<(), AppErr> {
    loop {
        socket.send_text("tick")?;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn start_ws() -> Running {
    App::new()
        .config(transport_config(&[(
            "server.websocket.read_idle_timeout",
            json!("1s"),
        )]))
        .ws("/hold", hold_ws)
        .ws("/push", push_ws)
        .start()
        .await
        .expect("start")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_websocket_peer_that_never_answers_pings_is_closed_after_read_idle() {
    let running = start_ws().await;
    let (client, _) = tokio_tungstenite::connect_async(format!("ws://{}/hold", running.http))
        .await
        .expect("connect");
    // 不读 socket 的客户端不会回 Pong，服务端读泵在空闲期限内收不到任何入站帧。
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    let (_, mut read) = client.split();
    let ended = tokio::time::timeout(EVENT_LIMIT, async {
        while let Some(Ok(message)) = read.next().await {
            if message.is_close() {
                break;
            }
        }
    })
    .await;
    assert!(ended.is_ok(), "the server ends an idle WebSocket");
    let read_idle =
        "kxed_connection_read_timeout_total{protocol=\"websocket\",reason=\"read_idle\"}";
    assert_eq!(metric(running.http, read_idle).await, 1);
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reading_websocket_client_answers_pings_and_stays_open() {
    let running = start_ws().await;
    let (mut client, _) = tokio_tungstenite::connect_async(format!("ws://{}/push", running.http))
        .await
        .expect("connect");
    let deadline = Instant::now() + PAST_READ_IDLE;
    let mut texts = 0;
    while Instant::now() < deadline {
        let message = tokio::time::timeout(EVENT_LIMIT, client.next())
            .await
            .expect("frames keep arriving")
            .expect("stream open")
            .expect("frame");
        assert!(!message.is_close(), "a reading client is not idle");
        texts += usize::from(message.is_text());
    }
    assert!(texts >= 20, "received {texts} pushes");
    client.close(None).await.ok();
    running.shutdown().await.expect("shutdown");
}
