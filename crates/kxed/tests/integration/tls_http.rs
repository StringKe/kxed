//! HTTP 与 WebSocket 经进程内 TLS 终止：握手、热加载、坏文件、启动 fail-closed 与握手超时。

use super::tls_support::{
    client_config, connect, https_client, identity, metric, tls_config, CertFiles, Identity,
};
use futures_util::{SinkExt, StreamExt};
use kxed::net::{Ws, WsFrame};
use kxed::prelude::*;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn app(files: &CertFiles, overrides: &[(&str, &str)]) -> App {
    App::new()
        .config(tls_config(files, overrides))
        .routes(|router| {
            router.get("/hello", || async { "world" });
        })
        .ws("/echo", |mut socket: Ws| async move {
            while let Some(frame) = socket.recv().await? {
                if let WsFrame::Text(text) = frame {
                    socket.send_text(text)?;
                }
            }
            Ok(())
        })
}

async fn served_certificate(addr: std::net::SocketAddr, trusted: &[&Identity]) -> Vec<u8> {
    let stream = connect(addr, client_config(trusted, &[b"http/1.1"]))
        .await
        .expect("TLS connect");
    let certificates = stream
        .get_ref()
        .1
        .peer_certificates()
        .expect("peer certificate");
    certificates[0].as_ref().to_vec()
}

async fn get_hello<IO: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: &mut IO,
) -> String {
    stream
        .write_all(b"GET /hello HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .expect("write request");
    let mut buf = vec![0_u8; 4096];
    let mut response = String::new();
    while !response.ends_with("world") {
        let read = stream.read(&mut buf).await.expect("read response");
        assert!(
            read > 0,
            "connection closed before the response body: {response}"
        );
        response.push_str(&String::from_utf8_lossy(&buf[..read]));
    }
    response
}

#[tokio::test]
async fn https_requests_are_served_with_a_request_id() {
    let id = identity();
    let files = CertFiles::new(&id);
    let running = app(&files, &[]).start().await.expect("start");
    let url = format!("https://localhost:{}/hello", running.http_addr().port());
    let response = https_client(&[&id], &[b"http/1.1"])
        .get(url)
        .send()
        .await
        .expect("HTTPS request");
    let status = response.status();
    let request_id = response.headers().contains_key("x-request-id");
    let body = response.text().await.expect("body");
    running.shutdown().await.expect("shutdown");
    assert_eq!(status, 200);
    assert!(request_id);
    assert_eq!(body, "world");
}

#[tokio::test]
async fn a_replaced_certificate_reaches_new_connections_while_old_ones_keep_working() {
    let (first, second) = (identity(), identity());
    let files = CertFiles::new(&first);
    let running = app(&files, &[("server.tls.reload_interval", "1s")])
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();
    let mut old = connect(addr, client_config(&[&first], &[b"http/1.1"]))
        .await
        .expect("connect");
    assert_eq!(
        served_certificate(addr, &[&first]).await,
        first.der.as_ref()
    );

    files.write(&second.cert_pem, &second.key_pem);
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while served_certificate(addr, &[&first, &second]).await != second.der.as_ref() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the new certificate was never served"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let reloads = metric(
        running.management_addr().expect("management"),
        "kxed_tls_reload_total{outcome=\"ok\"}",
    )
    .await;
    let response = get_hello(&mut old).await;
    running.shutdown().await.expect("shutdown");
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(reloads >= 1);
}

#[tokio::test]
async fn a_mismatched_replacement_keeps_the_previous_certificate() {
    let (first, other) = (identity(), identity());
    let files = CertFiles::new(&first);
    let running = app(&files, &[("server.tls.reload_interval", "1s")])
        .start()
        .await
        .expect("start");
    let management = running.management_addr().expect("management");
    let errors = metric(management, "kxed_tls_reload_total{outcome=\"error\"}").await;
    files.write(&first.cert_pem, &other.key_pem);
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while metric(management, "kxed_tls_reload_total{outcome=\"error\"}").await == errors {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the bad key was never reported"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let served = served_certificate(running.http_addr(), &[&first]).await;
    running.shutdown().await.expect("shutdown");
    assert_eq!(served, first.der.as_ref());
}

#[tokio::test]
async fn a_key_that_does_not_match_fails_start_without_echoing_pem() {
    let (first, other) = (identity(), identity());
    let files = CertFiles::new(&first);
    files.write(&first.cert_pem, &other.key_pem);
    let error = app(&files, &[])
        .start()
        .await
        .err()
        .expect("start must fail")
        .to_string();
    assert!(error.contains("server.tls.key_path"), "{error}");
    assert!(
        !error.contains("PRIVATE KEY") && !error.contains("CERTIFICATE"),
        "{error}"
    );
}

#[tokio::test]
async fn a_client_that_never_says_hello_is_closed_at_the_handshake_timeout() {
    let id = identity();
    let files = CertFiles::new(&id);
    let running = app(&files, &[("server.tls.handshake_timeout", "200ms")])
        .start()
        .await
        .expect("start");
    let management = running.management_addr().expect("management");
    let failures = metric(
        management,
        "kxed_tls_handshake_failure_total{protocol=\"http\"}",
    )
    .await;
    let mut silent = tokio::net::TcpStream::connect(running.http_addr())
        .await
        .expect("connect");
    let mut buf = [0_u8; 1];
    let closed = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, silent.read(&mut buf)).await;
    let after = metric(
        management,
        "kxed_tls_handshake_failure_total{protocol=\"http\"}",
    )
    .await;
    running.shutdown().await.expect("shutdown");
    assert!(matches!(closed, Ok(Ok(0)) | Ok(Err(_))), "{closed:?}");
    assert!(after > failures);
}

#[tokio::test]
async fn websocket_upgrades_over_tls_on_the_http_port() {
    let id = identity();
    let files = CertFiles::new(&id);
    let running = app(&files, &[]).start().await.expect("start");
    let stream = connect(running.http_addr(), client_config(&[&id], &[b"http/1.1"]))
        .await
        .expect("connect");
    let (mut socket, _) = tokio_tungstenite::client_async("wss://localhost/echo", stream)
        .await
        .expect("WebSocket handshake");
    socket
        .send(tokio_tungstenite::tungstenite::Message::text("ping"))
        .await
        .expect("send");
    let echoed = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, socket.next())
        .await
        .expect("echo in time");
    drop(socket);
    running.shutdown().await.expect("shutdown");
    let echoed = echoed.expect("frame").expect("frame ok");
    assert_eq!(echoed.into_text().expect("text").as_str(), "ping");
}

/// 公开连接关闭的进程只有运维 HTTP 面，探针按明文访问，不需要证书。
#[tokio::test]
async fn a_process_without_public_connections_keeps_its_http_listener_plain() {
    let id = identity();
    let files = CertFiles::new(&id);
    let running = app(&files, &[("server.public.enabled", "false")])
        .start()
        .await
        .expect("start");
    let response = reqwest::get(format!("http://{}/healthz", running.http_addr()))
        .await
        .expect("plaintext probe");
    let status = response.status();
    running.shutdown().await.expect("shutdown");
    assert_eq!(status, 200);
}
