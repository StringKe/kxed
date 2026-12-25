//! `server.http.compression`：按 Accept-Encoding、content-type 与大小阈值压缩业务响应，operations 端点与长度未知的流不压缩。

use crate::transport_limits::transport_config;
use kxed::http::Body;
use kxed::http::header;
use kxed::net::{Ws, WsFrame};
use kxed::prelude::*;
use kxed::serde_json::{Value, json};

const LARGE: usize = 8 * 1024;

fn large_text() -> String {
    "kxed compresses repeated text. ".repeat(LARGE / 30)
}

fn app(overrides: &[(&str, Value)]) -> App {
    let mut config = vec![("server.http.compression.enabled", json!(true))];
    config.extend_from_slice(overrides);
    App::new()
        .config(transport_config(&config))
        .routes(|router| {
            router.get("/json", || async {
                Json(json!({ "items": vec!["kxed compresses repeated json"; 300] }))
            });
            router.get("/small", || async { "tiny" });
            router.get("/sse", || async {
                ([(header::CONTENT_TYPE, "text/event-stream")], large_text())
            });
            router.get("/png", || async {
                ([(header::CONTENT_TYPE, "image/png")], vec![0_u8; LARGE])
            });
            router.get("/stream", || async {
                let chunks = (0..8).map(|_| Ok::<_, std::io::Error>(large_text()));
                (
                    [(header::CONTENT_TYPE, "text/plain")],
                    Body::from_stream(futures_util::stream::iter(chunks)),
                )
            });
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

/// WebSocket 与压缩共用公网端口：带 `Accept-Encoding` 的 upgrade 仍拿到 101 并能收发。
async fn websocket_echo(addr: std::net::SocketAddr) -> String {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    let mut request = format!("ws://{addr}/echo").into_client_request().unwrap();
    request
        .headers_mut()
        .insert(header::ACCEPT_ENCODING, "gzip, br".parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("WebSocket handshake");
    socket.send(Message::text("ping")).await.expect("send");
    let reply = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, socket.next())
        .await
        .expect("echo in time")
        .expect("frame")
        .expect("frame ok");
    reply.into_text().expect("text").as_str().to_owned()
}

fn raw_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_gzip()
        .no_brotli()
        .no_zstd()
        .no_proxy()
        .build()
        .unwrap()
}

async fn encoding(
    client: &reqwest::Client,
    url: String,
    accept: &str,
) -> (u16, Option<String>, Option<String>) {
    let response = client
        .get(url)
        .header(header::ACCEPT_ENCODING, accept)
        .send()
        .await
        .expect("request");
    let header_text = |name| {
        response
            .headers()
            .get(name)
            .map(|value: &reqwest::header::HeaderValue| value.to_str().unwrap().to_owned())
    };
    (
        response.status().as_u16(),
        header_text(header::CONTENT_ENCODING),
        header_text(header::VARY),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn large_json_is_compressed_for_each_negotiated_encoding_and_decodes_back() {
    let running = app(&[]).start().await.expect("start");
    let base = format!("http://{}", running.http_addr());
    let raw = raw_client();
    let mut negotiated = Vec::new();
    for accept in ["gzip", "br", "zstd"] {
        negotiated.push(encoding(&raw, format!("{base}/json"), accept).await);
    }
    let decoding = reqwest::Client::builder().no_proxy().build().unwrap();
    let decoded: Value = decoding
        .get(format!("{base}/json"))
        .send()
        .await
        .expect("request")
        .json()
        .await
        .expect("decoded JSON");
    running.shutdown().await.expect("shutdown");
    for ((status, encoding, vary), expected) in negotiated.into_iter().zip(["gzip", "br", "zstd"]) {
        assert_eq!(status, 200);
        assert_eq!(encoding.as_deref(), Some(expected));
        assert!(vary.unwrap_or_default().contains("accept-encoding"));
    }
    assert_eq!(decoded["items"].as_array().map(Vec::len), Some(300));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn small_sse_images_streams_and_operations_stay_identity() {
    let running = app(&[]).start().await.expect("start");
    let base = format!("http://{}", running.http_addr());
    let raw = raw_client();
    let mut results = Vec::new();
    for path in ["/small", "/sse", "/png", "/stream", "/metrics"] {
        results.push((path, encoding(&raw, format!("{base}{path}"), "gzip").await));
    }
    let echoed = websocket_echo(running.http_addr()).await;
    running.shutdown().await.expect("shutdown");
    assert_eq!(echoed, "ping");
    for (path, (status, encoding, _)) in results {
        assert_eq!(status, 200, "{path}");
        assert_eq!(encoding, None, "{path}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refusing_identity_without_an_alternative_stays_uncompressed() {
    let running = app(&[("server.http.compression.encodings", json!(["gzip"]))])
        .start()
        .await
        .expect("start");
    let url = format!("http://{}/json", running.http_addr());
    let (status, encoding, vary) = encoding(&raw_client(), url, "br, identity;q=0").await;
    running.shutdown().await.expect("shutdown");
    assert_eq!(status, 200);
    assert_eq!(encoding, None);
    assert!(vary.unwrap_or_default().contains("accept-encoding"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compression_is_off_by_default() {
    let running = App::new()
        .config(transport_config(&[]))
        .routes(|router| {
            router.get("/text", || async { large_text() });
        })
        .start()
        .await
        .expect("start");
    let url = format!("http://{}/text", running.http_addr());
    let (status, encoding, _) = encoding(&raw_client(), url, "gzip").await;
    running.shutdown().await.expect("shutdown");
    assert_eq!(status, 200);
    assert_eq!(encoding, None);
}
