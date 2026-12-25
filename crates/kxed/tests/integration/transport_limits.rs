//! `server.connections.*` 与 `server.udp.max_bindings` 由配置决定：全局上限、按来源配额与豁免网段。

use kxed::app::Running;
use kxed::error::Reject;
use kxed::net::{Tcp, TcpService, Udp, UdpService, Uid, Ws};
use kxed::prelude::*;
use kxed::serde_json::{Value, json};
use kxed_core::testing::EVENT_LIMIT;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub(crate) fn transport_config(overrides: &[(&str, Value)]) -> ConfigLoader {
    let mut loader = ConfigLoader::testing();
    for (path, value) in [
        ("fabric.cluster.bind", json!("127.0.0.1:0")),
        ("fabric.gossip.bind", json!("127.0.0.1:0")),
        ("server.http.bind", json!("127.0.0.1:0")),
        ("server.tcp.bind", json!("127.0.0.1:0")),
        ("server.udp.bind", json!("127.0.0.1:0")),
        ("tasks.storage.url", json!("sqlite::memory:")),
    ]
    .into_iter()
    .chain(overrides.iter().cloned())
    {
        loader = loader.with_override(path, value).unwrap();
    }
    loader
}

pub(crate) async fn http_get(addr: SocketAddr, path: &str, headers: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n{headers}Connection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("request");
    let mut response = Vec::new();
    let _ = tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut response)).await;
    String::from_utf8_lossy(&response).into_owned()
}

/// `http_get` 的完整响应拆成状态码与响应体。
pub(crate) fn split_response(response: &str) -> (u16, &str) {
    let status = response
        .split_whitespace()
        .nth(1)
        .and_then(|status| status.parse().ok())
        .unwrap_or_else(|| panic!("no status line in {response:?}"));
    let body = response.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    (status, body)
}

pub(crate) async fn metric(addr: SocketAddr, series: &str) -> u64 {
    let metrics = http_get(addr, "/metrics", "").await;
    metrics
        .lines()
        .find_map(|line| {
            line.strip_prefix(series)?
                .strip_prefix(' ')?
                .trim()
                .parse()
                .ok()
        })
        .unwrap_or_else(|| panic!("{series} is not exported"))
}

const UPGRADE: &str = "Upgrade: websocket\r\nConnection: upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";

async fn upgrade_status(addr: SocketAddr) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET /hold HTTP/1.1\r\nHost: {addr}\r\n{UPGRADE}\r\n");
    stream.write_all(request.as_bytes()).await.expect("upgrade");
    let mut head = [0_u8; 12];
    tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        stream.read_exact(&mut head),
    )
    .await
    .expect("upgrade response in time")
    .expect("upgrade response");
    String::from_utf8_lossy(&head).into_owned()
}

async fn hold_tcp(mut socket: Tcp) -> Result<(), AppErr> {
    while socket.recv().await?.is_some() {}
    Ok(())
}

async fn hold_ws(mut socket: Ws) -> Result<(), AppErr> {
    while socket.recv().await?.is_some() {}
    Ok(())
}

async fn start(overrides: &[(&str, Value)]) -> Running {
    App::new()
        .config(transport_config(overrides))
        .tcp("main", TcpService::new(hold_tcp))
        .ws("/hold", hold_ws)
        .start()
        .await
        .expect("start")
}

async fn wait_open(running: &Running, open: u64) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while metric(running.http, "kxed_connection_in_flight").await != open {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("connections were admitted");
}

async fn closed_by_server(stream: &mut tokio::net::TcpStream) -> bool {
    let mut byte = [0_u8; 1];
    matches!(
        tokio::time::timeout(EVENT_LIMIT, stream.read(&mut byte)).await,
        Ok(Ok(0) | Err(_))
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connections_stop_at_server_connections_max() {
    let running = start(&[("server.connections.max", json!(2))]).await;
    let tcp = running.tcp_addr("main").expect("TCP listener");
    let _first = tokio::net::TcpStream::connect(tcp).await.unwrap();
    let _second = tokio::net::TcpStream::connect(tcp).await.unwrap();
    wait_open(&running, 2).await;

    let mut third = tokio::net::TcpStream::connect(tcp).await.unwrap();
    assert!(
        closed_by_server(&mut third).await,
        "the third connection is closed"
    );
    assert_eq!(upgrade_status(running.http).await, "HTTP/1.1 503");
    assert_eq!(metric(running.http, "kxed_connection_limit").await, 2);
    assert_eq!(
        metric(
            running.http,
            "kxed_connection_admission_reject_total{protocol=\"tcp\",reason=\"busy\"}"
        )
        .await,
        1
    );
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_source_cannot_take_more_than_its_quota() {
    let running = start(&[
        ("server.connections.max_per_source", json!(1)),
        ("server.connections.exempt_sources", json!([])),
    ])
    .await;
    let tcp = running.tcp_addr("main").expect("TCP listener");
    let _first = tokio::net::TcpStream::connect(tcp).await.unwrap();
    wait_open(&running, 1).await;

    let mut second = tokio::net::TcpStream::connect(tcp).await.unwrap();
    assert!(
        closed_by_server(&mut second).await,
        "the source is over quota"
    );
    assert_eq!(upgrade_status(running.http).await, "HTTP/1.1 429");
    for protocol in ["tcp", "websocket"] {
        let series = format!(
            "kxed_connection_admission_reject_total{{protocol=\"{protocol}\",reason=\"source_busy\"}}"
        );
        assert_eq!(metric(running.http, &series).await, 1, "{protocol}");
    }
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_closed_connection_returns_its_source_slot() {
    let running = start(&[
        ("server.connections.max_per_source", json!(1)),
        ("server.connections.exempt_sources", json!([])),
    ])
    .await;
    // 每轮等上一条连接收口后再升级成功一次；名额不归还时第二轮一直是 429。
    for _ in 0..3 {
        tokio::time::timeout(EVENT_LIMIT, async {
            while upgrade_status(running.http).await != "HTTP/1.1 101" {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the source slot came back after the connection closed");
    }
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn loopback_is_exempt_from_the_source_quota_by_default() {
    let running = start(&[("server.connections.max_per_source", json!(1))]).await;
    let tcp = running.tcp_addr("main").expect("TCP listener");
    let mut held = Vec::new();
    for _ in 0..3 {
        held.push(tokio::net::TcpStream::connect(tcp).await.unwrap());
    }
    wait_open(&running, 3).await;
    running.shutdown().await.expect("shutdown");
}

async fn bind_claimed(packet: Udp) -> Result<(), AppErr> {
    let reply = match packet.bind(Uid(packet.bytes().clone())) {
        Ok(()) => Bytes::from_static(b"bound"),
        Err(Reject::Busy) => Bytes::from_static(b"busy"),
        Err(other) => return Err(other.into()),
    };
    packet.reply_bytes(reply)?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn udp_bindings_stop_at_server_udp_max_bindings() {
    let running = App::new()
        .config(transport_config(&[("server.udp.max_bindings", json!(1))]))
        .udp("main", UdpService::new(bind_claimed))
        .start()
        .await
        .expect("start");
    let target = running.udp_addr("main").expect("UDP listener");
    // 客户端留到最后才关：先关掉的端口可能被下一个客户端拿到，同一来源地址重绑不占新名额。
    let mut clients = Vec::new();
    let mut replies = Vec::new();
    for uid in [b"user-a", b"user-b"] {
        let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        client.send_to(uid, target).await.unwrap();
        let mut buffer = [0_u8; 16];
        let (length, _) = tokio::time::timeout(
            kxed_core::testing::EVENT_LIMIT,
            client.recv_from(&mut buffer),
        )
        .await
        .expect("UDP reply in time")
        .expect("UDP reply");
        replies.push(buffer[..length].to_vec());
        clients.push(client);
    }
    running.shutdown().await.expect("shutdown");
    assert_eq!(replies, [b"bound".to_vec(), b"busy".to_vec()]);
}
