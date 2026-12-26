//! 伴生跳转端口（`server.tls.http_redirect_bind`）真实装配回归测试：
//! 验证 `TransportPlugin::spawn_servers` 挂接的跳转监听受 `bound_operations`（4 KiB 413 与超时 408）保护，
//! 并将白名单 Host 308 跳转至实际 HTTPS 监听端口、拒绝未授权 Host。

use super::shutdown::{http_shutdown_runtime, read_until, serve_http_as};
use super::*;
use tokio::io::AsyncWriteExt;

/// 经真实 `App::start` 启动带 `server.tls.http_redirect_bind` 的伴生跳转端口：
/// 若 `spawn_servers` 漏掉 `bound_operations`，超限 POST 会返回 400 而非 413，此用例必红。
#[cfg(any(feature = "tls", feature = "tls-ring"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn real_redirect_listener_enforces_bound_operations_and_redirects_to_https_port() {
    let generated =
        rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).expect("self-signed cert");
    let dir = tempfile::tempdir().expect("tempdir");
    let cert_path = dir.path().join("tls.crt");
    let key_path = dir.path().join("tls.key");
    std::fs::write(&cert_path, generated.cert.pem()).expect("write cert");
    std::fs::write(&key_path, generated.signing_key.serialize_pem()).expect("write key");

    let cert_str = cert_path.display().to_string();
    let key_str = key_path.display().to_string();
    let mut loader = crate::config::ConfigLoader::testing();
    for (k, v) in [
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("server.http.bind", "127.0.0.1:0"),
        ("server.tcp.bind", "127.0.0.1:0"),
        ("server.udp.bind", "127.0.0.1:0"),
        ("server.management.bind", "127.0.0.1:0"),
        ("tasks.storage.url", "sqlite::memory:"),
        ("server.tls.enabled", "true"),
        ("server.tls.cert_path", cert_str.as_str()),
        ("server.tls.key_path", key_str.as_str()),
        ("server.tls.http_redirect_bind", "127.0.0.1:0"),
    ] {
        loader = loader.with_override(k, v).expect("override");
    }
    loader = loader
        .with_override(
            "server.tls.certs",
            serde_json::json!([{
                "domains": ["localhost"],
                "cert_path": cert_str,
                "key_path": key_str,
            }]),
        )
        .expect("override certs");

    let running = crate::App::new()
        .config(loader)
        .routes(|router| {
            router.get("/hello", || async { "hello" });
        })
        .start()
        .await
        .expect("start app with tls redirect listener");

    let https_port = running.http_addr().port();
    let redirect_addr = running
        .app()
        .state::<crate::assembly::TransportState>()
        .expect("TransportState")
        .http_redirect
        .expect("http_redirect listener must be bound");

    // 1. 超过 4 KiB 的 POST 必须被 `bound_operations` 拦成 413（若漏套则会落进 redirect_router 返回 400）。
    let mut c1 = tokio::net::TcpStream::connect(redirect_addr).await.unwrap();
    let body = vec![b'a'; 5 * 1024];
    let hdr = format!(
        "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    c1.write_all(hdr.as_bytes()).await.unwrap();
    let _ = c1.write_all(&body).await;
    let resp1 = read_until(&mut c1, "\r\n\r\n").await;
    assert!(
        resp1.starts_with("HTTP/1.1 413"),
        "real redirect listener must reject >4KiB body with 413 via bound_operations, got: {resp1}"
    );

    // 2. 白名单 Host 的 GET 必须 308 跳转至实际 HTTPS 监听端口。
    let mut c2 = tokio::net::TcpStream::connect(redirect_addr).await.unwrap();
    c2.write_all(b"GET /hello?x=1 HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let resp2 = read_until(&mut c2, "\r\n\r\n").await;
    assert!(resp2.starts_with("HTTP/1.1 308"), "got: {resp2}");
    let expected_loc = format!("location: https://localhost:{https_port}/hello?x=1\r\n");
    assert!(
        resp2.to_ascii_lowercase().contains(&expected_loc),
        "expected {expected_loc:?} in {resp2}"
    );

    // 3. 未授权 Host 必须返回 400 且不带 Location。
    let mut c3 = tokio::net::TcpStream::connect(redirect_addr).await.unwrap();
    c3.write_all(b"GET /hello HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let resp3 = read_until(&mut c3, "\r\n\r\n").await;
    assert!(resp3.starts_with("HTTP/1.1 400"), "got: {resp3}");
    assert!(
        !resp3.to_ascii_lowercase().contains("location:"),
        "untrusted host must not emit Location: {resp3}"
    );

    running.shutdown().await.expect("shutdown");
}

/// `bound_operations_for` 超时守卫对挂起请求返回 408。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bound_operations_for_times_out_hanging_request_with_408() {
    let runtime = http_shutdown_runtime().await;
    let slow = AxumRouter::new().fallback(|_req: kxed_core::http::Request| async {
        std::future::pending::<kxed_core::http::Response>().await
    });
    let slow_addr = serve_http_as(
        &runtime,
        crate::assembly::transport::bound_operations_for(slow, Duration::from_millis(80)),
        crate::server::HttpListener::Business,
    )
    .await;
    let mut c = tokio::net::TcpStream::connect(slow_addr).await.unwrap();
    c.write_all(b"GET /slow HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let resp = read_until(&mut c, "\r\n\r\n").await;
    assert!(resp.starts_with("HTTP/1.1 408"), "got: {resp}");
    runtime.shutdown().await.expect("shutdown");
}
