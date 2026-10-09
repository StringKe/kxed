//! 业务 TCP 经进程内 TLS：长度前缀帧往返，服务端结束后对端读到完整尾帧与关闭。

use super::tls_support::{client_config, connect, identity, tls_config, CertFiles};
use kxed::net::{Tcp, TcpService};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn length_prefixed_frames_round_trip_over_tls() {
    let id = identity();
    let files = CertFiles::new(&id);
    let running = App::new()
        .config(tls_config(&files, &[("server.tls.listeners.tcp", "true")]))
        .tcp(
            "main",
            TcpService::new(|mut socket: Tcp| async move {
                if let Some(frame) = socket.recv().await? {
                    socket.send_bytes(frame)?;
                }
                socket.send_bytes(Bytes::from_static(b"BYE"))?;
                Ok(())
            }),
        )
        .start()
        .await
        .expect("start");
    let addr = running.tcp_addr("main").expect("TCP listener");
    let mut stream = connect(addr, client_config(&[&id], &[]))
        .await
        .expect("TLS connect");
    stream
        .write_all(b"\x05\x00\x00\x00hello")
        .await
        .expect("write frame");
    stream.flush().await.expect("flush");
    let mut received = Vec::new();
    let read = tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut received)).await;
    running.shutdown().await.expect("shutdown");
    assert!(matches!(read, Ok(Ok(_))), "{read:?}");
    assert_eq!(received, b"\x05\x00\x00\x00hello\x03\x00\x00\x00BYE");
}

#[tokio::test]
async fn a_plaintext_client_on_a_tls_tcp_listener_never_reaches_the_handler() {
    let id = identity();
    let files = CertFiles::new(&id);
    let handled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = handled.clone();
    let running = App::new()
        .config(tls_config(&files, &[("server.tls.listeners.tcp", "true")]))
        .tcp(
            "main",
            TcpService::new(move |_socket: Tcp| {
                let seen = seen.clone();
                async move {
                    seen.store(true, std::sync::atomic::Ordering::SeqCst);
                    Ok(())
                }
            }),
        )
        .start()
        .await
        .expect("start");
    let mut plain = tokio::net::TcpStream::connect(running.tcp_addr("main").expect("TCP listener"))
        .await
        .expect("connect");
    plain
        .write_all(b"\x05\x00\x00\x00hello")
        .await
        .expect("write");
    let mut buf = Vec::new();
    let closed = tokio::time::timeout(EVENT_LIMIT, plain.read_to_end(&mut buf)).await;
    running.shutdown().await.expect("shutdown");
    assert!(
        closed.is_ok(),
        "the server must close a connection that fails the handshake"
    );
    assert!(!handled.load(std::sync::atomic::Ordering::SeqCst));
}
