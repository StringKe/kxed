use crate::auth::{generate_nonce, AuthKey, HandshakeBinding, HandshakeRole, MAC_LEN, NONCE_LEN};
use crate::session::{
    auth_transcript, encode_hello_with_magic, exchange_hello, PeerHello, HELLO_MAGIC_AUTH,
};
use crate::wire_shape::{WireShape, WireShapes};
use crate::{NodeCapabilities, NodeId, TaskAdmissionGates};
use kxed_core::SecretString;
use std::io::ErrorKind;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const SHARED: &str = "fabric-shared-secret-0123456789abcdef";
const ALPHA: &str = "secret-alpha-0123456789abcdef-0123";
const BETA: &str = "secret-beta-0123456789abcdef-01234";

fn sample_hello(id: u128) -> PeerHello {
    PeerHello {
        node: NodeId(id),
        generation: 1,
        capabilities: NodeCapabilities::ALL,
        task_gates: TaskAdmissionGates::OPEN,
    }
}

fn key(secret: &str) -> AuthKey {
    AuthKey::from_secret(&SecretString::from(secret))
}

async fn hello(
    stream: &mut TcpStream,
    id: u128,
    key: Option<&AuthKey>,
    role: HandshakeRole,
) -> std::io::Result<PeerHello> {
    exchange_hello(stream, sample_hello(id), &WireShapes::default(), key, role)
        .await
        .map(|(remote, _)| remote)
}

/// 起一个只接一条连接的 responder，返回它的地址与握手结果。
async fn responder(
    key: Option<AuthKey>,
    role: HandshakeRole,
) -> (
    std::net::SocketAddr,
    tokio::task::JoinHandle<std::io::Result<PeerHello>>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        hello(&mut stream, 1, key.as_ref(), role).await
    });
    (addr, task)
}

#[tokio::test]
async fn identical_psk_handshake_succeeds() {
    let (addr, server) = responder(Some(key(SHARED)), HandshakeRole::Responder).await;
    let mut client = TcpStream::connect(addr).await.unwrap();
    let remote = hello(&mut client, 2, Some(&key(SHARED)), HandshakeRole::Initiator)
        .await
        .unwrap();
    assert_eq!(remote.node, NodeId(1));
    assert_eq!(server.await.unwrap().unwrap().node, NodeId(2));
}

#[tokio::test]
async fn mismatched_psk_handshake_fails() {
    let (addr, server) = responder(Some(key(ALPHA)), HandshakeRole::Responder).await;
    let mut client = TcpStream::connect(addr).await.unwrap();
    let client_res = hello(&mut client, 2, Some(&key(BETA)), HandshakeRole::Initiator).await;
    assert_eq!(client_res.unwrap_err().kind(), ErrorKind::PermissionDenied);
    assert_eq!(
        server.await.unwrap().unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
}

#[tokio::test]
async fn auth_node_rejects_plain_node() {
    let (addr, server) = responder(Some(key(ALPHA)), HandshakeRole::Responder).await;
    let mut client = TcpStream::connect(addr).await.unwrap();
    let client_res = hello(&mut client, 2, None, HandshakeRole::Initiator).await;
    assert_eq!(client_res.unwrap_err().kind(), ErrorKind::PermissionDenied);
    assert_eq!(
        server.await.unwrap().unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
}

#[tokio::test]
async fn plain_node_rejects_auth_node() {
    let (addr, server) = responder(None, HandshakeRole::Responder).await;
    let mut client = TcpStream::connect(addr).await.unwrap();
    let client_res = hello(&mut client, 2, Some(&key(BETA)), HandshakeRole::Initiator).await;
    assert_eq!(client_res.unwrap_err().kind(), ErrorKind::PermissionDenied);
    assert_eq!(
        server.await.unwrap().unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
}

#[tokio::test]
async fn rejects_arbitrary_http_probe() {
    let (addr, server) = responder(Some(key(ALPHA)), HandshakeRole::Responder).await;
    let mut client = TcpStream::connect(addr).await.unwrap();
    client.write_all(b"GET / HTTP/1.1\r\n\r\n").await.unwrap();
    assert_eq!(
        server.await.unwrap().unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
}

/// FBT-01 回归：不持 PSK 的第三方把两侧握手逐字节中继，双方都必须拒绝。
/// MAC 绑定了本条连接的两端地址，中继方自己那两条连接的地址与被中继方不同。
#[tokio::test]
async fn a_relay_cannot_bridge_two_authenticated_handshakes() {
    let (responder_addr, responder) = responder(Some(key(SHARED)), HandshakeRole::Responder).await;
    let relay_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = relay_listener.local_addr().unwrap();
    let relay = tokio::spawn(async move {
        let (mut victim, _) = relay_listener.accept().await.unwrap();
        let mut upstream = TcpStream::connect(responder_addr).await.unwrap();
        let _ = tokio::io::copy_bidirectional(&mut victim, &mut upstream).await;
    });

    let mut initiator_stream = TcpStream::connect(relay_addr).await.unwrap();
    let initiator = hello(
        &mut initiator_stream,
        2,
        Some(&key(SHARED)),
        HandshakeRole::Initiator,
    )
    .await;
    assert_eq!(
        initiator.unwrap_err().kind(),
        ErrorKind::PermissionDenied,
        "a relayed handshake must fail closed"
    );
    let responder = responder.await.unwrap();
    assert_eq!(responder.unwrap_err().kind(), ErrorKind::PermissionDenied);
    relay.abort();
}

/// 角色 domain separation：两端都按 Initiator 计算 MAC 时握手不成立，
/// 一侧的应答因此不能当作另一侧的应答使用。
#[tokio::test]
async fn two_initiators_cannot_complete_a_handshake() {
    let (addr, server) = responder(Some(key(SHARED)), HandshakeRole::Initiator).await;
    let mut client = TcpStream::connect(addr).await.unwrap();
    let client_res = hello(&mut client, 2, Some(&key(SHARED)), HandshakeRole::Initiator).await;
    assert_eq!(client_res.unwrap_err().kind(), ErrorKind::PermissionDenied);
    assert_eq!(
        server.await.unwrap().unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
}

/// responder 先验后发：不持 PSK 的探测方连不到任何可搬运的 MAC 字节。
#[tokio::test]
async fn a_responder_never_emits_a_mac_to_an_unauthenticated_peer() {
    let (addr, server) = responder(Some(key(ALPHA)), HandshakeRole::Responder).await;
    let mut probe = TcpStream::connect(addr).await.unwrap();
    let empty_hello =
        encode_hello_with_magic(sample_hello(1), HELLO_MAGIC_AUTH, &WireShapes::default());
    let mut echoed = vec![0u8; empty_hello.len() + NONCE_LEN];
    probe.read_exact(&mut echoed).await.unwrap();
    probe.write_all(&echoed).await.unwrap();
    probe.write_all(&[0u8; MAC_LEN]).await.unwrap();
    let mut mac = [0u8; MAC_LEN];
    assert!(
        probe.read_exact(&mut mac).await.is_err(),
        "the responder answered an invalid MAC with its own MAC"
    );
    assert_eq!(
        server.await.unwrap().unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
}

/// MAC 覆盖 Hello 的形状表：链路上改动形状表任一字节，即使对端用真实 PSK 算出 MAC，
/// 发起方也按 PermissionDenied 拒绝，而不是接受一份被篡改的形状表。
#[tokio::test]
async fn a_tampered_shape_trailer_fails_the_mac() {
    let shared = key(SHARED);
    let shapes = WireShapes::new(vec![WireShape { id: 40, shape: 7 }]).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let responder_key = shared.clone();
    let initiator_hello_len =
        encode_hello_with_magic(sample_hello(2), HELLO_MAGIC_AUTH, &WireShapes::default()).len();
    let responder_shapes = shapes.clone();
    let tampering = tokio::spawn(async move {
        let (mut stream, peer) = listener.accept().await.unwrap();
        let mut initiator_hello = vec![0u8; initiator_hello_len];
        stream.read_exact(&mut initiator_hello).await.unwrap();
        let mut initiator_nonce = [0u8; NONCE_LEN];
        stream.read_exact(&mut initiator_nonce).await.unwrap();
        let honest = encode_hello_with_magic(sample_hello(1), HELLO_MAGIC_AUTH, &responder_shapes);
        let nonce = generate_nonce();
        let binding = HandshakeBinding::from_stream(
            HandshakeRole::Responder,
            stream.local_addr().unwrap(),
            peer,
        );
        let transcript = auth_transcript(
            HandshakeRole::Responder,
            binding,
            honest.clone(),
            nonce,
            initiator_hello,
            initiator_nonce,
        );
        let mac = responder_key.compute_mac(&transcript.mac_input(HandshakeRole::Responder));
        let mut tampered = honest;
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        stream.write_all(&tampered).await.unwrap();
        stream.write_all(&nonce).await.unwrap();
        let mut initiator_mac = [0u8; MAC_LEN];
        stream.read_exact(&mut initiator_mac).await.unwrap();
        let _ = stream.write_all(&mac).await;
    });

    let mut client = TcpStream::connect(addr).await.unwrap();
    let result = hello(&mut client, 2, Some(&shared), HandshakeRole::Initiator).await;
    assert_eq!(result.unwrap_err().kind(), ErrorKind::PermissionDenied);
    tampering.await.unwrap();
}
