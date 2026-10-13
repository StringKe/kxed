//! 业务 TCP 与 UDP handler 必须和 HTTP、WebSocket 一样拿到 plugin 提供的 state，
//! UDP 还要能 push 给别的协议上绑定的 uid，并向别的协议上加入的 topic 广播。

use kxed::error::Reject;
use kxed::net::{Tcp, TcpService, Udp, UdpService, Uid};
use kxed::plugin::{Plugin, PluginResult, PluginRun};
use kxed::prelude::*;
use kxed::presence::BroadcastError;
use std::sync::OnceLock;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const TCP_PEER: &[u8] = b"state-tcp-peer";
const TOPIC: &str = "state-room";

static UDP_CTX: OnceLock<AppCtx> = OnceLock::new();

struct Greeting(&'static str);

struct GreetingPlugin;

impl Plugin for GreetingPlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.provide(Greeting("hello-from-plugin"))?;
        Ok(())
    }
}

#[event]
#[derive(Debug, PartialEq, Eq)]
struct Relayed {
    greeting: String,
}

async fn tcp(mut socket: Tcp) -> Result<(), AppErr> {
    let greeting = socket
        .app()
        .state::<Greeting>()
        .map_or("missing", |greeting| greeting.0);
    let scoped = socket.request_context().is_some() && socket.app().identity().is_none();
    socket.bind(Uid(Bytes::from_static(TCP_PEER)))?;
    socket.join(TOPIC)?;
    socket.send_bytes(Bytes::from(format!("{greeting}:{scoped}")))?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

async fn udp(packet: Udp) -> Result<(), AppErr> {
    let greeting = packet
        .app()
        .state::<Greeting>()
        .map_or("missing", |greeting| greeting.0);
    let _ = UDP_CTX.set(packet.app().clone());
    let relayed = Relayed {
        greeting: greeting.to_owned(),
    };
    if packet.bytes() == &Bytes::from_static(b"relay") {
        packet
            .push(Uid(Bytes::from_static(TCP_PEER)), relayed)
            .await?;
    } else if packet.bytes() == &Bytes::from_static(b"broadcast") {
        packet.broadcast(TOPIC, relayed).await?;
    }
    // 回复比入站数据报长，超出未绑定来源的反放大预算，先 bind 让来源成为已认证。
    packet.bind(Uid(Bytes::from_static(b"udp-client")))?;
    packet.reply_bytes(Bytes::from(greeting))?;
    Ok(())
}

async fn read_frame(stream: &mut tokio::net::TcpStream) -> Vec<u8> {
    let mut length = [0_u8; 4];
    tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        stream.read_exact(&mut length),
    )
    .await
    .expect("TCP frame timeout")
    .expect("TCP frame length");
    let mut body = vec![0_u8; u32::from_le_bytes(length) as usize];
    stream.read_exact(&mut body).await.expect("TCP frame body");
    body
}

async fn read_datagram(socket: &tokio::net::UdpSocket) -> Vec<u8> {
    let mut buffer = [0_u8; 256];
    let (length, _) = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        socket.recv_from(&mut buffer),
    )
    .await
    .expect("UDP timeout")
    .expect("UDP receive");
    buffer[..length].to_vec()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tcp_and_udp_handlers_read_plugin_state() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(GreetingPlugin)
        .tcp("main", TcpService::new(tcp))
        .udp("main", UdpService::new(udp))
        .start()
        .await
        .expect("start");

    let mut tcp_client = tokio::net::TcpStream::connect(running.tcp_addr("main").unwrap())
        .await
        .expect("TCP connect");
    assert_eq!(read_frame(&mut tcp_client).await, b"hello-from-plugin:true");

    let udp_client = tokio::net::UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("UDP bind");
    udp_client
        .send_to(b"relay", running.udp_addr("main").unwrap())
        .await
        .expect("UDP send");
    assert_eq!(read_datagram(&udp_client).await, b"hello-from-plugin");
    let expected = Relayed {
        greeting: "hello-from-plugin".to_owned(),
    };
    let relayed = read_frame(&mut tcp_client).await;
    assert_eq!(
        kxed::__private::decode_payload::<Relayed>(&relayed).expect("decode relayed event"),
        expected
    );

    udp_client
        .send_to(b"broadcast", running.udp_addr("main").unwrap())
        .await
        .expect("UDP send");
    assert_eq!(read_datagram(&udp_client).await, b"hello-from-plugin");
    let broadcast = read_frame(&mut tcp_client).await;
    assert_eq!(
        kxed::__private::decode_payload::<Relayed>(&broadcast).expect("decode broadcast event"),
        expected
    );

    tcp_client.shutdown().await.expect("TCP shutdown");
    drop(tcp_client);
    running.shutdown().await.expect("shutdown");
    let stale = UDP_CTX.get().expect("the UDP handler ran").clone();
    assert_eq!(
        stale.broadcast(TOPIC, expected).await,
        Err(BroadcastError::Rejected(Reject::Closed))
    );
}
