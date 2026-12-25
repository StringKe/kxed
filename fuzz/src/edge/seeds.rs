use super::{ALLOWED, MAX_BEARER, URI};

pub(crate) fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let mut stream = vec![2u8, 3, 0, 9, 0];
    for payload in [&b"ping"[..], &b""[..], &[7u8; 300][..]] {
        stream.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        stream.extend_from_slice(payload);
    }
    let lines: [(u8, &str); 8] = [
        (0, "req-42.a"),
        (1, "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01"),
        (2, "Bearer abc.def"),
        (3, "https://app.example.com"),
        (4, "app.example.com"),
        (ALLOWED, "https://app.example.com"),
        (URI, "https://app.example.com/orders?id=7"),
        (MAX_BEARER, "................................"),
    ];
    let mut http = Vec::new();
    for (kind, value) in lines {
        http.push(kind);
        http.extend_from_slice(value.as_bytes());
        http.push(b'\n');
    }
    let forwarded_lines: [(u8, &str); 3] = [
        (0, "1.2.3.4, 10.0.0.9"),
        (1, "198.51.100.5"),
        (2, "for=\"[2001:db8::1]:4711\""),
    ];
    let mut forwarded = Vec::new();
    for (kind, value) in forwarded_lines {
        forwarded.push(kind);
        forwarded.extend_from_slice(value.as_bytes());
        forwarded.push(b'\n');
    }
    let mut grpc = vec![16u8, 0, 2, 2, 0, 4, 0];
    for payload in [&b"abc"[..], &[9u8; 16][..]] {
        grpc.push(0);
        grpc.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        grpc.extend_from_slice(payload);
    }
    let mut oversized = vec![16u8, 0, 0, 1];
    oversized.extend_from_slice(&17u32.to_be_bytes());
    let mut ws_plain = Vec::new();
    for (kind, value) in [
        (0u8, "websocket"),
        (1, "Upgrade"),
        (2, "dGhlIHNhbXBsZSBub25jZQ=="),
        (3, "13"),
    ] {
        ws_plain.push(kind);
        ws_plain.extend_from_slice(value.as_bytes());
        ws_plain.push(b'\n');
    }
    let mut ws_deflate = ws_plain.clone();
    for (kind, value) in [
        (4u8, "permessage-deflate; client_max_window_bits"),
        (5, "kxed.v1"),
    ] {
        ws_deflate.push(kind);
        ws_deflate.extend_from_slice(value.as_bytes());
        ws_deflate.push(b'\n');
    }
    vec![
        ("tcp_length_prefix", stream),
        ("grpc_message_limit", grpc),
        ("grpc_message_limit", oversized),
        ("http_headers", http),
        (
            "http_route_dispatch",
            b"/api/items/42\napi.example.com".to_vec(),
        ),
        (
            "http_route_dispatch",
            b"/bot123%3Aabc/send\nINGEST.EXAMPLE.COM:8443".to_vec(),
        ),
        ("http_route_dispatch", b"/admin/\nexample.com".to_vec()),
        ("canonical_path", b"/a/b%20c".to_vec()),
        ("canonical_path", b"/static/app.js".to_vec()),
        (
            "channel_request",
            br#"{"type":"subscribe","topic":"orders.42","ref":"1","payload":{"since":7},"resume":true}"#
                .to_vec(),
        ),
        ("forwarded_headers", forwarded),
        (
            "forwarded_chain",
            b"\x03\x006.6.6.6, 203.0.113.7\n\x0010.1.0.4, 10.0.0.5\n".to_vec(),
        ),
        (
            "forwarded_chain",
            b"\x01\x02for=198.51.100.4, for=\"10.0.0.5:80\"\n".to_vec(),
        ),
        (
            "forwarded_chain",
            b"\x01\x016.6.6.6\n\x02for=198.51.100.4, for=10.0.0.5\n".to_vec(),
        ),
        (
            "forwarded_headers",
            b"\x02for=192.0.2.1;proto=https\n".to_vec(),
        ),
        (
            "maintenance_bypass",
            b"/_kxed/maintenance/fuzz-maintenance-secret".to_vec(),
        ),
        ("ws_handshake_parse", ws_plain),
        ("ws_handshake_parse", ws_deflate),
    ]
}
