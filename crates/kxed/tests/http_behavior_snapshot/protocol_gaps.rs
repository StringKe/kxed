//! 补录协议缺口快照：CORS 拒绝来源、WebSocket 握手拒绝矩阵、HTTP/1 畸形头 400 与 CL+TE keep-alive 实测探针。

use crate::{parse_raw_response, raw_exchange, snapshot_config, start_snapshot_app};
use kxed::http::TrailingSlashPolicy;
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

async fn read_one_response(stream: &mut TcpStream) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let n = stream.read(&mut chunk).await.ok()?;
            if n == 0 {
                return (!buf.is_empty()).then_some(buf);
            }
            buf.extend_from_slice(&chunk[..n]);
            let Some(head_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
                continue;
            };
            let head = String::from_utf8_lossy(&buf[..head_end]);
            let content_len = head
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.trim()
                        .eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            if buf.len() >= head_end + 4 + content_len {
                return Some(buf);
            }
        }
    })
    .await
    .expect("read HTTP response in time")
}

#[cfg(feature = "security")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cors_preflight_rejects_unauthorized_origin_without_allow_origin() {
    use kxed::plugins::security::SecurityPlugin;
    use kxed::serde_json::json;
    use reqwest::header;

    let running = App::new()
        .config(snapshot_config(&[(
            "security.cors.allow_origins",
            json!(["https://client.example"]),
        )]))
        .plugin(SecurityPlugin::new())
        .routes(|router| {
            router.post("/api/cors", || async { "posted" });
        })
        .start()
        .await
        .expect("start cors app");
    let base = format!("http://{}", running.http_addr());
    let client = crate::no_redirect_client();

    let denied = client
        .request(reqwest::Method::OPTIONS, format!("{base}/api/cors"))
        .header(header::ORIGIN, "https://unauthorized.example")
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
        .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "content-type")
        .send()
        .await
        .expect("denied preflight");
    assert_eq!(denied.status(), 200);
    assert!(
        !denied
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
    );
    assert!(
        !denied
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
    );
    assert_eq!(denied.text().await.expect("denied body"), "");

    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_handshake_rejection_matrix_matches_golden_contract() {
    let running = App::new()
        .config(snapshot_config(&[]))
        .routes(|router| {
            router.ws("/api/ws", |socket| async move {
                drop(socket);
                Ok(())
            });
        })
        .start()
        .await
        .expect("start ws snapshot app");
    let addr = running.http_addr();

    // 1. 缺失 Sec-WebSocket-Key -> 400
    let mut s1 = TcpStream::connect(addr).await.expect("connect missing_key");
    s1.write_all(
        format!(
            "GET /api/ws HTTP/1.1\r\nHost: {addr}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )
        .as_bytes(),
    )
    .await
    .expect("write missing_key");
    let missing_key =
        parse_raw_response(&read_one_response(&mut s1).await.expect("missing_key resp"));
    assert_eq!(missing_key.status, 400, "{:?}", missing_key.headers);

    // 2. 非法 Sec-WebSocket-Version: 12 -> 400
    let mut s2 = TcpStream::connect(addr).await.expect("connect bad_version");
    s2.write_all(
        format!(
            "GET /api/ws HTTP/1.1\r\nHost: {addr}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 12\r\n\r\n"
        )
        .as_bytes(),
    )
    .await
    .expect("write bad_version");
    let bad_version =
        parse_raw_response(&read_one_response(&mut s2).await.expect("bad_version resp"));
    assert_eq!(bad_version.status, 400, "{:?}", bad_version.headers);

    // 3. 非 GET 方法（POST）-> 405 且 Allow 含 GET
    let mut s3 = TcpStream::connect(addr)
        .await
        .expect("connect wrong_method");
    s3.write_all(
        format!(
            "POST /api/ws HTTP/1.1\r\nHost: {addr}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nContent-Length: 0\r\n\r\n"
        )
        .as_bytes(),
    )
    .await
    .expect("write wrong_method");
    let wrong_method =
        parse_raw_response(&read_one_response(&mut s3).await.expect("wrong_method resp"));
    assert_eq!(wrong_method.status, 405, "{:?}", wrong_method.headers);
    let allow = wrong_method
        .headers
        .get("allow")
        .map(String::as_str)
        .unwrap_or_default();
    assert!(allow.contains("GET"), "allow={allow:?}");

    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_http1_headers_return_400() {
    let running = start_snapshot_app(TrailingSlashPolicy::Strict, &[], None).await;
    let addr = running.http_addr();

    let bad_name = raw_exchange(
        addr,
        format!("GET /api/ping HTTP/1.1\r\nHost: {addr}\r\nBad Header: value\r\nConnection: close\r\n\r\n")
            .as_bytes(),
    )
    .await;
    assert_eq!(bad_name.status, 400);

    let bare_cr = raw_exchange(
        addr,
        format!(
            "GET /api/ping HTTP/1.1\r\nHost: {addr}\r\nX-Test: a\rb\r\nConnection: close\r\n\r\n"
        )
        .as_bytes(),
    )
    .await;
    assert_eq!(bare_cr.status, 400);

    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cl_and_te_keep_alive_connection_behavior_probe() {
    let running = start_snapshot_app(TrailingSlashPolicy::Strict, &[], None).await;
    let addr = running.http_addr();

    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let first_req = format!(
        "POST /api/raw HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"
    );
    stream
        .write_all(first_req.as_bytes())
        .await
        .expect("write CL+TE request");

    let first_bytes = read_one_response(&mut stream)
        .await
        .expect("first CL+TE response");
    let first_resp = parse_raw_response(&first_bytes);
    assert_eq!(first_resp.status, 200);
    assert_eq!(first_resp.body, "0");
    assert_eq!(
        first_resp.headers.get("connection").map(String::as_str),
        Some("close"),
        "RFC 9112 §6.3: CL+TE response must send Connection: close"
    );

    // 尝试在同一条 TCP 连接上发送第二条 GET /api/ping，断言服务端已强制关闭连接。
    let second_req = format!("GET /api/ping HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    let reused = match stream.write_all(second_req.as_bytes()).await {
        Err(_) => false,
        Ok(()) => read_one_response(&mut stream).await.is_some(),
    };
    assert!(
        !reused,
        "RFC 9112 §6.3: connection must be closed after CL+TE response"
    );

    running.shutdown().await.expect("shutdown");
}
