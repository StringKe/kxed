//! `kxed::extract::Multipart`：字段解析，总量受 `server.http.max_body_bytes` 约束，上传节奏受 `body_idle_timeout` 约束。

use crate::transport_limits::transport_config;
use kxed::extract::Multipart;
use kxed::prelude::*;
use kxed::serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Default)]
struct Received(AtomicUsize);

fn app(overrides: &[(&str, kxed::serde_json::Value)], received: Arc<Received>) -> App {
    App::new()
        .runtime_config(transport_config(overrides))
        .routes(move |router| {
            let received = received.clone();
            router.post("/upload", move |mut form: Multipart| {
                let received = received.clone();
                async move {
                    let mut fields = Vec::new();
                    while let Some(field) =
                        form.next_field().await.map_err(|error| error.to_string())?
                    {
                        let name = field.name().unwrap_or_default().to_owned();
                        let bytes = field.bytes().await.map_err(|error| error.to_string())?;
                        received.0.fetch_add(bytes.len(), Ordering::Relaxed);
                        fields.push(format!("{name}={}", bytes.len()));
                    }
                    Ok::<_, String>(fields.join(","))
                }
            });
        })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn text_fields_and_files_are_parsed() {
    let running = app(&[], Arc::default()).start().await.expect("start");
    let form = reqwest::multipart::Form::new()
        .text("title", "report")
        .text("owner", "alice")
        .part(
            "file",
            reqwest::multipart::Part::bytes(vec![7_u8; 2048]).file_name("a.bin"),
        );
    let response = reqwest::Client::new()
        .post(format!("http://{}/upload", running.http_addr()))
        .multipart(form)
        .send()
        .await
        .expect("upload");
    let status = response.status();
    let body = response.text().await.expect("body");
    running.shutdown().await.expect("shutdown");
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, "title=6,owner=5,file=2048");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_upload_over_max_body_bytes_is_413_and_closes() {
    let received = Arc::new(Received::default());
    let running = app(
        &[("server.http.max_body_bytes", json!(4096))],
        received.clone(),
    )
    .start()
    .await
    .expect("start");
    let form = reqwest::multipart::Form::new().part(
        "file",
        reqwest::multipart::Part::bytes(vec![1_u8; 64 * 1024]).file_name("big.bin"),
    );
    let response = reqwest::Client::new()
        .post(format!("http://{}/upload", running.http_addr()))
        .multipart(form)
        .send()
        .await
        .expect("upload");
    let status = response.status();
    let connection = response.headers().get("connection").cloned();
    running.shutdown().await.expect("shutdown");
    assert_eq!(status, 413);
    assert_eq!(
        connection.as_ref().map(|value| value.to_str().unwrap()),
        Some("close")
    );
    assert_eq!(received.0.load(Ordering::Relaxed), 0);
}

/// 等待请求体时 handler 时钟暂停：handler_timeout 比 body_idle_timeout 短，触发的仍是 408。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stalled_upload_is_408_at_body_idle_timeout() {
    let running = app(
        &[
            ("server.http.body_idle_timeout", json!("300ms")),
            ("server.http.handler_timeout", json!("100ms")),
        ],
        Arc::default(),
    )
    .start()
    .await
    .expect("start");
    let addr = running.http_addr();
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let head = format!(
        "POST /upload HTTP/1.1\r\nHost: {addr}\r\nContent-Type: multipart/form-data; boundary=kxed\r\nContent-Length: 4096\r\n\r\n--kxed\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.bin\"\r\n\r\npartial"
    );
    stream.write_all(head.as_bytes()).await.expect("send head");
    let mut response = Vec::new();
    let read =
        tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut response)).await;
    running.shutdown().await.expect("shutdown");
    assert!(read.is_ok(), "the stalled upload was never answered");
    let response = String::from_utf8_lossy(&response);
    assert!(response.starts_with("HTTP/1.1 408"), "{response}");
}
