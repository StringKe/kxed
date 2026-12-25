//! 进程内 TLS 混合后量子密钥交换策略（`hybrid_preferred` / `hybrid_only` / `classic`）与握手指标。

use super::tls_support::{CertFiles, client_config_with_kx, connect, identity, metric, tls_config};
use kxed::prelude::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn app(files: &CertFiles, overrides: &[(&str, &str)]) -> App {
    App::new()
        .config(tls_config(files, overrides))
        .routes(|router| {
            router.get("/hello", || async { "world" });
        })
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
async fn hybrid_preferred_negotiates_x25519mlkem768_and_falls_back_for_classic_clients() {
    use rustls::crypto::aws_lc_rs::kx_group;

    let id = identity();
    let files = CertFiles::new(&id);
    let running = app(&files, &[("server.tls.min_version", "1.3")])
        .start()
        .await
        .expect("start");
    let management = running.management_addr().expect("management");
    let hybrid_metric =
        "kxed_tls_handshakes_total{protocol=\"http\",version=\"1.3\",key_exchange=\"hybrid_pq\"}";
    let classic_metric =
        "kxed_tls_handshakes_total{protocol=\"http\",version=\"1.3\",key_exchange=\"classic\"}";
    let hybrid_before = metric(management, hybrid_metric).await;
    let classic_before = metric(management, classic_metric).await;

    let hybrid_client = client_config_with_kx(
        &[&id],
        &[b"http/1.1"],
        vec![
            kx_group::X25519MLKEM768,
            kx_group::X25519,
            kx_group::SECP256R1,
        ],
    );
    let mut hybrid_stream = connect(running.http_addr(), hybrid_client)
        .await
        .expect("hybrid TLS connect");
    assert_eq!(
        hybrid_stream
            .get_ref()
            .1
            .negotiated_key_exchange_group()
            .map(|group| group.name()),
        Some(rustls::NamedGroup::X25519MLKEM768)
    );
    assert!(
        get_hello(&mut hybrid_stream)
            .await
            .starts_with("HTTP/1.1 200")
    );

    let classic_client = client_config_with_kx(
        &[&id],
        &[b"http/1.1"],
        vec![kx_group::X25519, kx_group::SECP256R1],
    );
    let mut classic_stream = connect(running.http_addr(), classic_client)
        .await
        .expect("classic TLS connect");
    assert_eq!(
        classic_stream
            .get_ref()
            .1
            .negotiated_key_exchange_group()
            .map(|group| group.name()),
        Some(rustls::NamedGroup::X25519)
    );
    assert!(
        get_hello(&mut classic_stream)
            .await
            .starts_with("HTTP/1.1 200")
    );

    let hybrid_after = metric(management, hybrid_metric).await;
    let classic_after = metric(management, classic_metric).await;
    running.shutdown().await.expect("shutdown");
    assert!(
        hybrid_after > hybrid_before,
        "{hybrid_after} vs {hybrid_before}"
    );
    assert!(
        classic_after > classic_before,
        "{classic_after} vs {classic_before}"
    );
}

#[tokio::test]
async fn hybrid_only_negotiates_x25519mlkem768_and_rejects_classic_only_clients() {
    use rustls::crypto::aws_lc_rs::kx_group;

    let id = identity();
    let files = CertFiles::new(&id);
    let running = app(
        &files,
        &[
            ("server.tls.min_version", "1.3"),
            ("server.tls.key_exchange_policy", "hybrid_only"),
        ],
    )
    .start()
    .await
    .expect("start");
    let management = running.management_addr().expect("management");
    let hybrid_metric =
        "kxed_tls_handshakes_total{protocol=\"http\",version=\"1.3\",key_exchange=\"hybrid_pq\"}";
    let hybrid_before = metric(management, hybrid_metric).await;

    let hybrid_client = client_config_with_kx(
        &[&id],
        &[b"http/1.1"],
        vec![kx_group::X25519MLKEM768, kx_group::X25519],
    );
    let mut hybrid_stream = connect(running.http_addr(), hybrid_client)
        .await
        .expect("hybrid TLS connect");
    assert_eq!(
        hybrid_stream
            .get_ref()
            .1
            .negotiated_key_exchange_group()
            .map(|group| group.name()),
        Some(rustls::NamedGroup::X25519MLKEM768)
    );
    assert!(
        get_hello(&mut hybrid_stream)
            .await
            .starts_with("HTTP/1.1 200")
    );

    let classic_client = client_config_with_kx(
        &[&id],
        &[b"http/1.1"],
        vec![kx_group::X25519, kx_group::SECP256R1],
    );
    assert!(
        connect(running.http_addr(), classic_client).await.is_err(),
        "classic-only client must be rejected under hybrid_only"
    );

    let hybrid_after = metric(management, hybrid_metric).await;
    running.shutdown().await.expect("shutdown");
    assert!(
        hybrid_after > hybrid_before,
        "{hybrid_after} vs {hybrid_before}"
    );
}

#[tokio::test]
async fn classic_policy_negotiates_classic_key_exchange_for_hybrid_clients() {
    use rustls::crypto::aws_lc_rs::kx_group;

    let id = identity();
    let files = CertFiles::new(&id);
    let running = app(
        &files,
        &[
            ("server.tls.min_version", "1.3"),
            ("server.tls.key_exchange_policy", "classic"),
        ],
    )
    .start()
    .await
    .expect("start");
    let management = running.management_addr().expect("management");
    let classic_metric =
        "kxed_tls_handshakes_total{protocol=\"http\",version=\"1.3\",key_exchange=\"classic\"}";
    let classic_before = metric(management, classic_metric).await;

    let hybrid_client = client_config_with_kx(
        &[&id],
        &[b"http/1.1"],
        vec![
            kx_group::X25519MLKEM768,
            kx_group::X25519,
            kx_group::SECP256R1,
        ],
    );
    let mut stream = connect(running.http_addr(), hybrid_client)
        .await
        .expect("classic TLS connect");
    assert_eq!(
        stream
            .get_ref()
            .1
            .negotiated_key_exchange_group()
            .map(|group| group.name()),
        Some(rustls::NamedGroup::X25519)
    );
    assert!(get_hello(&mut stream).await.starts_with("HTTP/1.1 200"));

    let classic_after = metric(management, classic_metric).await;
    running.shutdown().await.expect("shutdown");
    assert!(
        classic_after > classic_before,
        "{classic_after} vs {classic_before}"
    );
}
