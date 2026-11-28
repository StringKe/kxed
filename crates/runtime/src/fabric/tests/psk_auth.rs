use crate::fabric::auth::{FabricKey, FabricKeyring, HandshakeRole};
use crate::fabric::session::{
    exchange_hello, hello_version_mismatch, preamble, PeerHello, PREAMBLE_LEN,
};
use crate::fabric::wire_shape::WireShapes;
use crate::fabric::{NodeId, ProcessCapabilities, TaskAdmissionGates, HELLO_VERSION};
use kxed_core::SecretString;
use std::io::ErrorKind;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const SHARED: &str = "fabric-shared-secret-0123456789abcdef";
const ALPHA: &str = "secret-alpha-0123456789abcdef-0123";
const BETA: &str = "secret-beta-0123456789abcdef-01234";
/// 低位字节不重复的 NodeId：在抓到的密文里搜它的小端字节，确认 Hello 没有明文上线。
const VISIBLE_NODE: u128 = 0x5a5a_1234_5678_9abc_def0_1357_2468_ace1;

fn sample_hello(id: u128) -> PeerHello {
    PeerHello {
        node: NodeId(id),
        generation: 1,
        capabilities: ProcessCapabilities::ALL,
        task_gates: TaskAdmissionGates::OPEN,
    }
}

fn key(secret: &str) -> FabricKey {
    FabricKey::from_secret(&SecretString::from(secret))
}

async fn hello(
    stream: TcpStream,
    id: u128,
    key: &FabricKey,
    role: HandshakeRole,
) -> std::io::Result<PeerHello> {
    let keys = FabricKeyring::single(key.clone());
    exchange_hello(
        stream,
        sample_hello(id),
        &WireShapes::default(),
        &keys,
        role,
    )
    .await
    .map(|(_, remote, _)| remote)
}

/// 起一个只接一条连接的 responder，返回它的地址与握手结果。
async fn responder(
    key: FabricKey,
    role: HandshakeRole,
) -> (
    std::net::SocketAddr,
    tokio::task::JoinHandle<std::io::Result<PeerHello>>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        hello(stream, 1, &key, role).await
    });
    (addr, task)
}

async fn assert_both_denied(server_key: FabricKey, client_key: FabricKey) {
    let (addr, server) = responder(server_key, HandshakeRole::Responder).await;
    let client = TcpStream::connect(addr).await.unwrap();
    let client_result = hello(client, 2, &client_key, HandshakeRole::Initiator).await;
    assert_eq!(
        client_result.unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(
        server.await.unwrap().unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
}

#[tokio::test]
async fn identical_psk_handshake_succeeds() {
    let (addr, server) = responder(key(SHARED), HandshakeRole::Responder).await;
    let client = TcpStream::connect(addr).await.unwrap();
    let remote = hello(client, 2, &key(SHARED), HandshakeRole::Initiator)
        .await
        .unwrap();
    assert_eq!(remote.node, NodeId(1));
    assert_eq!(server.await.unwrap().unwrap().node, NodeId(2));
}

#[tokio::test]
async fn mismatched_psk_handshake_fails_on_both_sides() {
    assert_both_denied(key(ALPHA), key(BETA)).await;
}

/// 回环默认 key 是公开常量，与任何配置的 PSK 都不互通。
#[tokio::test]
async fn the_loopback_key_and_a_configured_psk_do_not_interoperate() {
    assert_both_denied(key(ALPHA), FabricKey::loopback()).await;
    assert_both_denied(FabricKey::loopback(), key(BETA)).await;
}

#[tokio::test]
async fn an_arbitrary_http_probe_is_not_a_fabric_peer() {
    let (addr, server) = responder(key(ALPHA), HandshakeRole::Responder).await;
    let mut client = TcpStream::connect(addr).await.unwrap();
    client.write_all(b"GET / HTTP/1.1\r\n\r\n").await.unwrap();
    assert_eq!(
        server.await.unwrap().unwrap_err().kind(),
        ErrorKind::InvalidData
    );
}

/// responder 先验后发：不持 PSK 的一方发来伪造的 msg1，responder 除 preamble 外不写出任何字节就断开。
#[tokio::test]
async fn a_responder_answers_a_forged_first_message_with_nothing_but_the_preamble() {
    let (addr, server) = responder(key(ALPHA), HandshakeRole::Responder).await;
    let mut probe = TcpStream::connect(addr).await.unwrap();
    probe.write_all(&preamble()).await.unwrap();
    let mut forged = 48u16.to_le_bytes().to_vec();
    forged.extend_from_slice(&[0x11; 48]);
    probe.write_all(&forged).await.unwrap();
    let mut answered = Vec::new();
    probe.read_to_end(&mut answered).await.unwrap();
    assert_eq!(answered, preamble());
    assert_eq!(
        server.await.unwrap().unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
}

/// 两端都按 initiator 发出 msg1 时互相解不开，握手不成立。
#[tokio::test]
async fn two_initiators_cannot_complete_a_handshake() {
    let (addr, server) = responder(key(SHARED), HandshakeRole::Initiator).await;
    let client = TcpStream::connect(addr).await.unwrap();
    let client_result = hello(client, 2, &key(SHARED), HandshakeRole::Initiator).await;
    assert_eq!(
        client_result.unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(
        server.await.unwrap().unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
}

#[tokio::test]
async fn a_different_preamble_version_is_reported_as_a_version_mismatch() {
    let (addr, server) = responder(key(SHARED), HandshakeRole::Responder).await;
    let mut client = TcpStream::connect(addr).await.unwrap();
    let mut newer = preamble();
    newer[PREAMBLE_LEN - 1] = HELLO_VERSION + 1;
    client.write_all(&newer).await.unwrap();
    let error = server.await.unwrap().unwrap_err();
    assert_eq!(hello_version_mismatch(&error), Some(HELLO_VERSION + 1));
}

/// 版本 8 的帧没有 trace 段，混跑会把 trace 字节解成 destination，所以握手阶段就拒绝。
#[tokio::test]
async fn a_version_8_peer_is_refused_at_the_preamble() {
    let (addr, server) = responder(key(SHARED), HandshakeRole::Responder).await;
    let mut client = TcpStream::connect(addr).await.unwrap();
    let mut older = preamble();
    older[PREAMBLE_LEN - 1] = 8;
    client.write_all(&older).await.unwrap();
    let error = server.await.unwrap().unwrap_err();
    assert_eq!(hello_version_mismatch(&error), Some(8));
}

/// 端口转发（DNAT）只搬字节：握手照常成立，中间看到的字节里没有明文 Hello。
#[tokio::test]
async fn a_forwarding_relay_neither_breaks_the_handshake_nor_sees_the_hello() {
    let (responder_addr, responder) = responder(key(SHARED), HandshakeRole::Responder).await;
    let relay_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = relay_listener.local_addr().unwrap();
    let captured = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let relay_capture = captured.clone();
    let relay = tokio::spawn(async move {
        let (mut downstream, _) = relay_listener.accept().await.unwrap();
        let mut upstream = TcpStream::connect(responder_addr).await.unwrap();
        let (mut down_read, mut down_write) = downstream.split();
        let (mut up_read, mut up_write) = upstream.split();
        let forward = async {
            let mut buffer = vec![0u8; 4096];
            while let Ok(count @ 1..) = down_read.read(&mut buffer).await {
                relay_capture.lock().extend_from_slice(&buffer[..count]);
                if up_write.write_all(&buffer[..count]).await.is_err() {
                    return;
                }
            }
        };
        let backward = tokio::io::copy(&mut up_read, &mut down_write);
        let _ = tokio::join!(forward, backward);
    });

    let initiator = TcpStream::connect(relay_addr).await.unwrap();
    let remote = hello(
        initiator,
        VISIBLE_NODE,
        &key(SHARED),
        HandshakeRole::Initiator,
    )
    .await
    .unwrap();
    assert_eq!(remote.node, NodeId(1));
    assert_eq!(responder.await.unwrap().unwrap().node, NodeId(VISIBLE_NODE));
    let captured = captured.lock().clone();
    let node = VISIBLE_NODE.to_le_bytes();
    assert!(!captured.windows(node.len()).any(|window| window == node));
    relay.abort();
}
