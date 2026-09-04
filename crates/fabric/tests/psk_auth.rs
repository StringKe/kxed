use kxed_core::SecretString;
use kxed_fabric::auth::{AuthKey, HandshakeRole};
use kxed_fabric::session::{exchange_hello, PeerHello};
use kxed_fabric::{NodeCapabilities, NodeId, TaskAdmissionGates};
use std::io::ErrorKind;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};

fn sample_hello(id: u128) -> PeerHello {
    PeerHello {
        node: NodeId(id),
        generation: 1,
        capabilities: NodeCapabilities::ALL,
        task_gates: TaskAdmissionGates::OPEN,
    }
}

#[tokio::test]
async fn identical_psk_handshake_succeeds() {
    let secret = SecretString::from("fabric-shared-secret-1234");
    let key_a = AuthKey::from_secret(&secret);
    let key_b = AuthKey::from_secret(&secret);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        exchange_hello(
            &mut stream,
            sample_hello(1),
            Some(&key_a),
            HandshakeRole::Responder,
        )
        .await
        .unwrap()
    });

    let mut client_stream = TcpStream::connect(addr).await.unwrap();
    let remote = exchange_hello(
        &mut client_stream,
        sample_hello(2),
        Some(&key_b),
        HandshakeRole::Initiator,
    )
    .await
    .unwrap();

    let server_remote = server.await.unwrap();
    assert_eq!(remote.node, NodeId(1));
    assert_eq!(server_remote.node, NodeId(2));
}

#[tokio::test]
async fn mismatched_psk_handshake_fails() {
    let key_a = AuthKey::from_secret(&SecretString::from("secret-alpha-1234"));
    let key_b = AuthKey::from_secret(&SecretString::from("secret-beta-5678"));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        exchange_hello(
            &mut stream,
            sample_hello(1),
            Some(&key_a),
            HandshakeRole::Responder,
        )
        .await
    });

    let mut client_stream = TcpStream::connect(addr).await.unwrap();
    let client_res = exchange_hello(
        &mut client_stream,
        sample_hello(2),
        Some(&key_b),
        HandshakeRole::Initiator,
    )
    .await;

    assert!(client_res.is_err());
    assert_eq!(client_res.unwrap_err().kind(), ErrorKind::PermissionDenied);

    let server_res = server.await.unwrap();
    assert!(server_res.is_err());
    assert_eq!(server_res.unwrap_err().kind(), ErrorKind::PermissionDenied);
}

#[tokio::test]
async fn auth_node_rejects_plain_node() {
    let key_a = AuthKey::from_secret(&SecretString::from("secret-alpha-1234"));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        exchange_hello(
            &mut stream,
            sample_hello(1),
            Some(&key_a),
            HandshakeRole::Responder,
        )
        .await
    });

    let mut client_stream = TcpStream::connect(addr).await.unwrap();
    let client_res = exchange_hello(
        &mut client_stream,
        sample_hello(2),
        None,
        HandshakeRole::Initiator,
    )
    .await;

    assert!(client_res.is_err());
    assert_eq!(client_res.unwrap_err().kind(), ErrorKind::PermissionDenied);

    let server_res = server.await.unwrap();
    assert!(server_res.is_err());
    assert_eq!(server_res.unwrap_err().kind(), ErrorKind::PermissionDenied);
}

#[tokio::test]
async fn plain_node_rejects_auth_node() {
    let key_b = AuthKey::from_secret(&SecretString::from("secret-beta-5678"));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        exchange_hello(&mut stream, sample_hello(1), None, HandshakeRole::Responder).await
    });

    let mut client_stream = TcpStream::connect(addr).await.unwrap();
    let client_res = exchange_hello(
        &mut client_stream,
        sample_hello(2),
        Some(&key_b),
        HandshakeRole::Initiator,
    )
    .await;

    assert!(client_res.is_err());
    assert_eq!(client_res.unwrap_err().kind(), ErrorKind::PermissionDenied);

    let server_res = server.await.unwrap();
    assert!(server_res.is_err());
    assert_eq!(server_res.unwrap_err().kind(), ErrorKind::PermissionDenied);
}

#[tokio::test]
async fn rejects_arbitrary_http_probe() {
    let key = AuthKey::from_secret(&SecretString::from("secret-alpha-1234"));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        exchange_hello(
            &mut stream,
            sample_hello(1),
            Some(&key),
            HandshakeRole::Responder,
        )
        .await
    });

    let mut client = TcpStream::connect(addr).await.unwrap();
    client.write_all(b"GET / HTTP/1.1\r\n\r\n").await.unwrap();

    let server_res = server.await.unwrap();
    assert!(server_res.is_err());
    assert_eq!(server_res.unwrap_err().kind(), ErrorKind::PermissionDenied);
}

/// FBT-01 回归：不持 PSK 的第三方把两侧握手逐字节中继，双方都必须拒绝。
/// MAC 绑定了本条连接的两端地址，中继方自己那两条连接的地址与被中继方不同。
#[tokio::test]
async fn a_relay_cannot_bridge_two_authenticated_handshakes() {
    let secret = SecretString::from("fabric-shared-secret-1234");
    let responder_key = AuthKey::from_secret(&secret);
    let initiator_key = AuthKey::from_secret(&secret);

    let responder_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let responder_addr = responder_listener.local_addr().unwrap();
    let responder = tokio::spawn(async move {
        let (mut stream, _) = responder_listener.accept().await.unwrap();
        exchange_hello(
            &mut stream,
            sample_hello(1),
            Some(&responder_key),
            HandshakeRole::Responder,
        )
        .await
    });

    let relay_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = relay_listener.local_addr().unwrap();
    let relay = tokio::spawn(async move {
        let (mut victim, _) = relay_listener.accept().await.unwrap();
        let mut upstream = TcpStream::connect(responder_addr).await.unwrap();
        let _ = tokio::io::copy_bidirectional(&mut victim, &mut upstream).await;
    });

    let mut initiator_stream = TcpStream::connect(relay_addr).await.unwrap();
    let initiator = exchange_hello(
        &mut initiator_stream,
        sample_hello(2),
        Some(&initiator_key),
        HandshakeRole::Initiator,
    )
    .await;

    assert!(initiator.is_err(), "the relayed initiator was accepted");
    assert_eq!(
        initiator.unwrap_err().kind(),
        ErrorKind::PermissionDenied,
        "a relayed handshake must fail closed"
    );
    let responder = responder.await.unwrap();
    assert!(responder.is_err(), "the relayed responder was accepted");
    assert_eq!(responder.unwrap_err().kind(), ErrorKind::PermissionDenied);
    relay.abort();
}

/// 角色 domain separation：两端都按 Initiator 计算 MAC 时握手不成立，
/// 一侧的应答因此不能当作另一侧的应答使用。
#[tokio::test]
async fn two_initiators_cannot_complete_a_handshake() {
    let secret = SecretString::from("fabric-shared-secret-1234");
    let server_key = AuthKey::from_secret(&secret);
    let client_key = AuthKey::from_secret(&secret);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        exchange_hello(
            &mut stream,
            sample_hello(1),
            Some(&server_key),
            HandshakeRole::Initiator,
        )
        .await
    });

    let mut client_stream = TcpStream::connect(addr).await.unwrap();
    let client = exchange_hello(
        &mut client_stream,
        sample_hello(2),
        Some(&client_key),
        HandshakeRole::Initiator,
    )
    .await;

    assert_eq!(client.unwrap_err().kind(), ErrorKind::PermissionDenied);
    assert_eq!(
        server.await.unwrap().unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
}

/// responder 先验后发：不持 PSK 的探测方连不到任何可搬运的 MAC 字节。
#[tokio::test]
async fn a_responder_never_emits_a_mac_to_an_unauthenticated_peer() {
    use tokio::io::AsyncReadExt;

    let key = AuthKey::from_secret(&SecretString::from("secret-alpha-1234"));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        exchange_hello(
            &mut stream,
            sample_hello(1),
            Some(&key),
            HandshakeRole::Responder,
        )
        .await
    });

    let mut probe = TcpStream::connect(addr).await.unwrap();
    let mut hello = [0u8; 49];
    probe.read_exact(&mut hello).await.unwrap();
    probe.write_all(&hello).await.unwrap();
    probe.write_all(&[0u8; 16]).await.unwrap();
    let mut mac = [0u8; 16];
    assert!(
        probe.read_exact(&mut mac).await.is_err(),
        "the responder answered an invalid MAC with its own MAC"
    );

    assert_eq!(
        server.await.unwrap().unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
}
