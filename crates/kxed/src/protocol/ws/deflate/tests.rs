use super::codec::{
    OP_TEXT, apply_mask, compress_payload, decompress_payload, encode_server_frame,
};
use super::transport::{encode_outbound_message, split_deflate_socket};
use super::{
    NEGOTIATED_EXTENSION_HEADER, SEC_WEBSOCKET_EXTENSIONS, derive_accept_key, negotiate_deflate,
};
use futures_util::{SinkExt, StreamExt};
use kxed_core::http::HeaderMap;
use kxed_core::http::ws::{Utf8Bytes, WsMessage as Message};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn headers_with_ext(values: &[&str]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for value in values {
        headers.append(SEC_WEBSOCKET_EXTENSIONS, value.parse().unwrap());
    }
    headers
}

fn sample_livecell_page_json(target_bytes: usize) -> String {
    let mut rows = String::with_capacity(target_bytes + 512);
    rows.push_str(
        r#"{"version":1,"page":"pg-admin-audit","revision":7,"event_id":"evt-nav-1","effects":[{"type":"morph","html":"<main class=\"lc-page\"><header class=\"lc-header\"><h1>审计日志</h1><div class=\"lc-toolbar\"><button data-lc-click=\"refresh\">刷新</button></div></header><table class=\"lc-table\"><thead><tr><th>时间</th><th>操作人</th><th>动作</th><th>目标</th><th>结果</th><th>IP</th></tr></thead><tbody>"#,
    );
    let mut idx = 0usize;
    while rows.len() < target_bytes {
        rows.push_str(&format!(
            r#"<tr data-row=\"{idx}\"><td>2026-12-12 00:25:{:02} +04</td><td>admin-{}</td><td>authz_decision</td><td>Employee::emp_{}</td><td><span class=\"badge badge-ok\">allow</span></td><td>87.200.63.144</td></tr>"#,
            idx % 60,
            idx % 12,
            1000 + idx
        ));
        idx += 1;
    }
    rows.push_str(r#"</tbody></table></main>"}]}"#);
    rows
}

fn encode_client_masked_frame(rsv1: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(14 + payload.len());
    let mut b0 = 0x80 | (opcode & 0x0f);
    if rsv1 {
        b0 |= 0x40;
    }
    out.push(b0);
    let len = payload.len();
    if len <= 125 {
        out.push(0x80 | len as u8);
    } else if len <= 65535 {
        out.push(0x80 | 126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(0x80 | 127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    let mask = [0x37, 0xfa, 0x21, 0x3d];
    out.extend_from_slice(&mask);
    let mut masked = payload.to_vec();
    apply_mask(&mut masked, mask);
    out.extend_from_slice(&masked);
    out
}

fn parse_server_frame(wire: &[u8]) -> (bool, bool, u8, &[u8]) {
    let fin = (wire[0] & 0x80) != 0;
    let rsv1 = (wire[0] & 0x40) != 0;
    let opcode = wire[0] & 0x0f;
    assert_eq!(wire[1] & 0x80, 0, "server frames must not be masked");
    let len_code = wire[1] & 0x7f;
    let (len, offset) = match len_code {
        0..=125 => (len_code as usize, 2),
        126 => (u16::from_be_bytes([wire[2], wire[3]]) as usize, 4),
        _ => (
            u64::from_be_bytes(wire[2..10].try_into().unwrap()) as usize,
            10,
        ),
    };
    (fin, rsv1, opcode, &wire[offset..offset + len])
}

#[test]
fn rfc6455_accept_key_matches_standard_vector() {
    assert_eq!(
        derive_accept_key(b"dGhlIHNhbXBsZSBub25jZQ=="),
        "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
    );
}

#[test]
fn negotiate_deflate_accepts_browsers_and_proxies_and_degrades_cleanly() {
    assert!(negotiate_deflate(&headers_with_ext(&[
        "permessage-deflate; client_max_window_bits"
    ])));
    assert!(negotiate_deflate(&headers_with_ext(&[
        "permessage-deflate"
    ])));
    assert!(negotiate_deflate(&headers_with_ext(&[
        "x-webkit-deflate-frame, permessage-deflate; server_no_context_takeover; client_no_context_takeover"
    ])));
    assert!(negotiate_deflate(&headers_with_ext(&[
        "permessage-deflate; server_max_window_bits=15; client_max_window_bits=15"
    ])));
    // 客户端要求缩小服务端窗口时优雅降级为不压缩。
    assert!(!negotiate_deflate(&headers_with_ext(&[
        "permessage-deflate; server_max_window_bits=12"
    ])));
    assert!(!negotiate_deflate(&headers_with_ext(&[
        "permessage-deflate; unknown_param=1"
    ])));
    assert!(!negotiate_deflate(&HeaderMap::new()));
}

#[test]
fn livecell_page_frames_compress_over_wire_and_round_trip_exact_bytes() {
    for (label, target) in [
        ("35KB_page", 35 * 1024),
        ("56KB_employees", 56 * 1024),
        ("200KB_audit_logs", 200 * 1024),
    ] {
        let json = sample_livecell_page_json(target);
        let raw_bytes = json.len();
        let wire_uncompressed = encode_server_frame(true, false, OP_TEXT, json.as_bytes()).len();
        let wire = encode_outbound_message(&Message::Text(Utf8Bytes::from(json.clone())));
        let (fin, rsv1, opcode, payload) = parse_server_frame(&wire);
        assert!(fin);
        assert!(rsv1, "{label} must set RSV1 for permessage-deflate");
        assert_eq!(opcode, OP_TEXT);

        let ratio = (1.0 - (wire.len() as f64 / wire_uncompressed as f64)) * 100.0;
        eprintln!(
            "[deflate-ratio] {label}: raw={raw_bytes}B uncompressed_wire={wire_uncompressed}B deflate_wire={}B saved={ratio:.2}%",
            wire.len()
        );
        assert!(
            ratio >= 75.0,
            "{label} expected >=75% compression, got {ratio:.2}% ({wire_uncompressed}B -> {}B)",
            wire.len()
        );

        let inflated = decompress_payload(payload, raw_bytes + 1024).unwrap();
        assert_eq!(inflated, json.as_bytes());
    }

    // 小控制帧（如 ack）跳过压缩，零膨胀。
    let ack = r#"{"$kxed":"ack","id":"evt-1"}"#;
    let ack_wire = encode_outbound_message(&Message::Text(Utf8Bytes::from_static(ack)));
    let (fin, rsv1, opcode, payload) = parse_server_frame(&ack_wire);
    assert!(fin);
    assert!(!rsv1);
    assert_eq!(opcode, OP_TEXT);
    assert_eq!(payload, ack.as_bytes());
}

#[test]
fn decompress_rejects_zip_bomb_exceeding_max_payload() {
    let huge = vec![b'A'; 128 * 1024];
    let compressed = compress_payload(&huge).expect("compressible");
    assert!(compressed.len() < 2048);
    let err = decompress_payload(&compressed, 64 * 1024).unwrap_err();
    let ws_err = crate::protocol::ws::plain::map_error(err);
    assert!(kxed_core::is_message_too_big(&ws_err));
}

#[tokio::test]
async fn deflate_transport_round_trips_compressed_frames_and_ping_pong() {
    let (client_io, server_io) = tokio::io::duplex(256 * 1024);
    let (mut sink, mut stream) = split_deflate_socket(server_io, 256 * 1024);
    let (mut client_read, mut client_write) = tokio::io::split(client_io);

    let outbound_json = sample_livecell_page_json(40 * 1024);
    let compressed_req = compress_payload(outbound_json.as_bytes()).unwrap();
    let client_frame = encode_client_masked_frame(true, OP_TEXT, &compressed_req);
    client_write.write_all(&client_frame).await.unwrap();
    client_write.flush().await.unwrap();

    let received = stream.next().await.unwrap().unwrap();
    let Message::Text(text) = received else {
        panic!("expected text frame");
    };
    assert_eq!(text.as_str(), outbound_json);

    sink.send(Message::Text(Utf8Bytes::from(outbound_json.clone())))
        .await
        .unwrap();
    let mut head = [0u8; 4];
    client_read.read_exact(&mut head[..2]).await.unwrap();
    assert_eq!(head[0], 0x80 | 0x40 | OP_TEXT);
    let len = match head[1] & 0x7f {
        n @ 0..=125 => n as usize,
        126 => {
            client_read.read_exact(&mut head[2..4]).await.unwrap();
            u16::from_be_bytes([head[2], head[3]]) as usize
        }
        _ => panic!("unexpected 64-bit length"),
    };
    let mut payload = vec![0u8; len];
    client_read.read_exact(&mut payload).await.unwrap();
    assert!(len < outbound_json.len() / 4);
    let inflated = decompress_payload(&payload, 256 * 1024).unwrap();
    assert_eq!(inflated, outbound_json.as_bytes());
}

#[tokio::test]
async fn http_upgrade_negotiates_permessage_deflate_end_to_end() {
    let server = crate::App::new()
        .config(crate::server::RuntimeConfig::ephemeral().unwrap())
        .ws("/ws-deflate", |mut ws| async move {
            while let Some(frame) = ws.recv().await? {
                if let kxed_core::WsFrame::Text(text) = frame {
                    let _ = ws.send_text(text);
                }
            }
            Ok(())
        })
        .start()
        .await
        .unwrap();
    let addr = server.http_addr();

    let mut tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    let key = "dGhlIHNhbXBsZSBub25jZQ==";
    let req = format!(
        "GET /ws-deflate HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Extensions: permessage-deflate; client_max_window_bits\r\n\r\n"
    );
    tcp.write_all(req.as_bytes()).await.unwrap();

    let mut resp = Vec::new();
    let mut byte = [0u8; 1];
    while !resp.ends_with(b"\r\n\r\n") {
        tcp.read_exact(&mut byte).await.unwrap();
        resp.push(byte[0]);
    }
    let resp_str = String::from_utf8(resp).unwrap();
    assert!(resp_str.starts_with("HTTP/1.1 101"), "{resp_str}");
    assert!(
        resp_str.to_ascii_lowercase().contains(&format!(
            "sec-websocket-extensions: {NEGOTIATED_EXTENSION_HEADER}"
        )),
        "missing negotiated extension header in:\n{resp_str}"
    );
    assert!(
        resp_str.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="),
        "bad Sec-WebSocket-Accept in:\n{resp_str}"
    );

    // 端到端发送 40KB Livecell 切页 JSON（未压缩上行 -> 服务端回显压缩下行）。
    let page_json = sample_livecell_page_json(40 * 1024);
    let client_frame = encode_client_masked_frame(false, OP_TEXT, page_json.as_bytes());
    tcp.write_all(&client_frame).await.unwrap();

    let mut hdr = [0u8; 4];
    tcp.read_exact(&mut hdr[..2]).await.unwrap();
    assert_eq!(hdr[0], 0x80 | 0x40 | OP_TEXT, "server reply must set RSV1");
    let wire_payload_len = match hdr[1] & 0x7f {
        n @ 0..=125 => n as usize,
        126 => {
            tcp.read_exact(&mut hdr[2..4]).await.unwrap();
            u16::from_be_bytes([hdr[2], hdr[3]]) as usize
        }
        _ => panic!("unexpected length"),
    };
    let mut payload = vec![0u8; wire_payload_len];
    tcp.read_exact(&mut payload).await.unwrap();
    assert!(wire_payload_len < page_json.len() / 4);
    let inflated = decompress_payload(&payload, 64 * 1024).unwrap();
    assert_eq!(inflated, page_json.as_bytes());

    // 无扩展头的客户端优雅降级为不压缩连接。
    let plain_url = format!("ws://{addr}/ws-deflate");
    let (mut plain, plain_resp) = tokio_tungstenite::connect_async(&plain_url).await.unwrap();
    assert!(plain_resp.headers().get(SEC_WEBSOCKET_EXTENSIONS).is_none());
    plain
        .send(tungstenite::Message::Text("plain-ok".into()))
        .await
        .unwrap();
    let echoed = plain.next().await.unwrap().unwrap();
    assert_eq!(echoed.to_text().unwrap(), "plain-ok");
    let _ = plain.close(None).await;

    drop(tcp);
    server.shutdown().await.unwrap();
}
