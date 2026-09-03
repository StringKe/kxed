use kxed_core::SecretString;
use kxed_fabric::auth::AuthKey;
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
        exchange_hello(&mut stream, sample_hello(1), Some(&key_a))
            .await
            .unwrap()
    });

    let mut client_stream = TcpStream::connect(addr).await.unwrap();
    let remote = exchange_hello(&mut client_stream, sample_hello(2), Some(&key_b))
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
        exchange_hello(&mut stream, sample_hello(1), Some(&key_a)).await
    });

    let mut client_stream = TcpStream::connect(addr).await.unwrap();
    let client_res = exchange_hello(&mut client_stream, sample_hello(2), Some(&key_b)).await;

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
        exchange_hello(&mut stream, sample_hello(1), Some(&key_a)).await
    });

    let mut client_stream = TcpStream::connect(addr).await.unwrap();
    let client_res = exchange_hello(&mut client_stream, sample_hello(2), None).await;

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
        exchange_hello(&mut stream, sample_hello(1), None).await
    });

    let mut client_stream = TcpStream::connect(addr).await.unwrap();
    let client_res = exchange_hello(&mut client_stream, sample_hello(2), Some(&key_b)).await;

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
        exchange_hello(&mut stream, sample_hello(1), Some(&key)).await
    });

    let mut client = TcpStream::connect(addr).await.unwrap();
    client.write_all(b"GET / HTTP/1.1\r\n\r\n").await.unwrap();

    let server_res = server.await.unwrap();
    assert!(server_res.is_err());
    assert_eq!(server_res.unwrap_err().kind(), ErrorKind::PermissionDenied);
}
