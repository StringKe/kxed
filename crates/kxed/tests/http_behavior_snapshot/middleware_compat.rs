//! CORS 预检响应头与压缩中间件和 SSE 共存时的即时首帧到达快照。

use crate::snapshot_config;
use kxed::prelude::*;
use kxed::serde_json::json;

#[cfg(feature = "security")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cors_preflight_headers_and_plain_options_match_golden_contract() {
    use kxed::plugins::security::SecurityPlugin;
    use reqwest::header;

    let running = App::new()
        .config(snapshot_config(&[(
            "security.cors.allow_origins",
            json!(["https://client.example"]),
        )]))
        .plugin(SecurityPlugin::new())
        .routes(|router| {
            router.route(
                "/api/cors",
                kxed::http::post(|| async { "posted" }).options(|| async { "plain-options" }),
            );
        })
        .start()
        .await
        .expect("start cors app");
    let base = format!("http://{}", running.http_addr());
    let client = crate::no_redirect_client();

    let preflight = client
        .request(reqwest::Method::OPTIONS, format!("{base}/api/cors"))
        .header(header::ORIGIN, "https://client.example")
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
        .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "content-type")
        .send()
        .await
        .expect("preflight");
    assert_eq!(preflight.status(), 200);
    assert_eq!(
        preflight.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "https://client.example"
    );
    let methods = preflight.headers()[header::ACCESS_CONTROL_ALLOW_METHODS]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(methods.contains("POST"), "{methods}");
    let headers = preflight.headers()[header::ACCESS_CONTROL_ALLOW_HEADERS]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(
        headers.to_ascii_lowercase().contains("content-type"),
        "{headers}"
    );
    assert!(preflight.headers().contains_key(header::VARY));
    assert_eq!(preflight.text().await.expect("preflight body"), "");

    // 不带 Access-Control-Request-Method 的普通 OPTIONS 透传业务路由。
    let plain = client
        .request(reqwest::Method::OPTIONS, format!("{base}/api/cors"))
        .header(header::ORIGIN, "https://client.example")
        .send()
        .await
        .expect("plain options");
    assert_eq!(plain.status(), 200);
    assert_eq!(plain.text().await.expect("plain body"), "plain-options");

    running.shutdown().await.expect("shutdown");
}

#[cfg(feature = "compression")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compression_middleware_does_not_buffer_sse_first_frame() {
    use kxed::http::sse::{Event, Sse};
    use kxed_core::testing::EVENT_LIMIT;
    use std::convert::Infallible;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;
    use tokio::sync::Notify;

    let release = Arc::new(Notify::new());
    let release_for_route = release.clone();
    let running = App::new()
        .config(snapshot_config(&[(
            "server.http.compression.enabled",
            json!(true),
        )]))
        .routes(move |router| {
            router.get("/api/sse", move |ctx: AppCtx| {
                let release = release_for_route.clone();
                async move {
                    let stream = futures_util::stream::unfold(
                        (false, release),
                        |(sent, release)| async move {
                            if !sent {
                                Some((
                                    Ok::<Event, Infallible>(Event::default().data("first")),
                                    (true, release),
                                ))
                            } else {
                                release.notified().await;
                                None
                            }
                        },
                    );
                    Sse::new(&ctx, stream)
                }
            });
        })
        .start()
        .await
        .expect("start sse compression app");
    let addr = running.http_addr();

    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let req = format!(
        "GET /api/sse HTTP/1.1\r\nHost: {addr}\r\nAccept-Encoding: gzip, br\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.expect("write");

    // 流尚未结束前，首帧必须立即到达且不被压缩层缓冲。
    let mut received = String::new();
    let mut buf = [0u8; 512];
    tokio::time::timeout(EVENT_LIMIT, async {
        while !received.contains("data: first\n\n") {
            let n = stream.read(&mut buf).await.expect("read sse");
            assert!(n > 0, "EOF before SSE first frame: {received:?}");
            received.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
    })
    .await
    .expect("SSE first frame arrived without buffering");

    let (head, _) = received.split_once("\r\n\r\n").expect("http head");
    let head_lower = head.to_ascii_lowercase();
    assert!(head.starts_with("HTTP/1.1 200"), "{head:?}");
    assert!(
        head_lower.contains("content-type: text/event-stream"),
        "{head:?}"
    );
    assert!(!head_lower.contains("content-encoding:"), "{head:?}");

    release.notify_waiters();
    drop(stream);
    running.shutdown().await.expect("shutdown");
}
