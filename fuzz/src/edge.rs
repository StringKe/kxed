//! 进程边界上的入站解析：业务 TCP 的长度前缀切帧，流式 gRPC 请求的单条消息上限，HTTP 请求头里的 request id、
//! traceparent、Bearer 凭据与 Origin，请求路径规范化，以及可信代理写入的来源地址。

use bytes::{Bytes, BytesMut};
use kxed::axum::http::{HeaderMap, HeaderName, HeaderValue, Uri};
use kxed::limits::MAX_TCP_PAYLOAD;
use std::net::IpAddr;

/// 把 `chunks` 依次追加进同一个缓冲并尽量切帧，返回切出的帧与是否以错误结束。
fn frames<'a>(chunks: impl IntoIterator<Item = &'a [u8]>) -> (Vec<Bytes>, bool) {
    let mut buffer = BytesMut::new();
    let mut frames = Vec::new();
    for chunk in chunks {
        buffer.extend_from_slice(chunk);
        loop {
            match kxed::fuzz_entry::tcp_frame(&mut buffer) {
                Ok(Some(frame)) => frames.push(frame),
                Ok(None) => break,
                Err(_) => return (frames, true),
            }
        }
    }
    (frames, false)
}

/// 首字节是分段数 n，随后 n 个 u16 LE 分段长度，其余是字节流；返回各分段与完整字节流。
fn segmented(data: &[u8]) -> Option<(Vec<&[u8]>, &[u8])> {
    let (count, rest) = data.split_first()?;
    let (cuts, bytes) = rest.split_at_checked(usize::from(*count) * 2)?;
    let mut remaining = bytes;
    let mut chunks = Vec::new();
    for cut in cuts.chunks_exact(2) {
        let cut = usize::from(u16::from_le_bytes([cut[0], cut[1]]));
        let (head, tail) = remaining.split_at(cut.min(remaining.len()));
        chunks.push(head);
        remaining = tail;
    }
    chunks.push(remaining);
    Some((chunks, bytes))
}

/// 输入格式同 `segmented`。同一字节流不论怎么分段到达，切出的帧与结局都相同；每帧不超过上限，重编码得到原字节。
pub fn tcp_length_prefix(data: &[u8]) -> bool {
    let Some((chunks, bytes)) = segmented(data) else {
        return false;
    };
    let whole = frames([bytes]);
    assert_eq!(
        frames(chunks),
        whole,
        "segmentation changed the decoded frames"
    );
    let mut encoded = BytesMut::new();
    for frame in &whole.0 {
        assert!(frame.len() <= MAX_TCP_PAYLOAD);
        let length = u32::try_from(frame.len()).expect("a decoded frame fits u32");
        encoded.extend_from_slice(&length.to_le_bytes());
        encoded.extend_from_slice(frame);
    }
    assert!(bytes.starts_with(&encoded));
    !whole.0.is_empty()
}

const GRPC_HEADER: usize = 5;

/// 参照模型：逐条读 `compressed(1) + length(4, big-endian)` 帧头，任一声明长度超过上限即拒绝；末尾不完整的帧头或消息体放行。
fn grpc_reference(limit: u64, bytes: &[u8]) -> bool {
    let mut offset = 0usize;
    while let Some(header) = bytes.get(offset..offset.saturating_add(GRPC_HEADER)) {
        let declared = u32::from_be_bytes([header[1], header[2], header[3], header[4]]);
        if u64::from(declared) > limit {
            return false;
        }
        offset = offset.saturating_add(GRPC_HEADER + declared as usize);
    }
    true
}

/// 前两个字节是 u16 LE 单条消息上限，其余格式同 `segmented`。流式 gRPC 请求体不论怎么分段到达，
/// 放行与否都与参照模型一致：放行的流里每条声明长度都不超过上限。
pub fn grpc_message_limit(data: &[u8]) -> bool {
    let Some((limit, rest)) = data.split_first_chunk::<2>() else {
        return false;
    };
    let limit = usize::from(u16::from_le_bytes(*limit));
    let Some((chunks, bytes)) = segmented(rest) else {
        return false;
    };
    let expected = grpc_reference(limit as u64, bytes);
    assert_eq!(
        kxed::fuzz_entry::grpc_message_limit(limit, [bytes]),
        expected
    );
    assert_eq!(
        kxed::fuzz_entry::grpc_message_limit(limit, chunks),
        expected,
        "segmentation changed the admission"
    );
    expected && bytes.len() >= GRPC_HEADER
}

const HEADERS: [&str; 6] = [
    "x-request-id",
    "traceparent",
    "authorization",
    "origin",
    "host",
    "x-forwarded-host",
];
const ALLOWED: u8 = 6;
const URI: u8 = 7;
const MAX_BEARER: u8 = 8;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 每行首字节选含义：0 到 5 是请求头，6 是 Origin 白名单项，7 是请求 URI，8 的行长是 Bearer 上限。
/// 接受的 request id 只含安全字符且原样沿用；接受的 traceparent 是规范小写形式；
/// 接受的 Bearer 凭据非空、不含空白且不超过上限；白名单逐字节命中。
pub fn http_headers(data: &[u8]) -> bool {
    let mut headers = HeaderMap::new();
    let (mut allowed, mut uri, mut max) = (Vec::new(), Uri::default(), 64);
    for line in data.split(|byte| *byte == b'\n') {
        let Some((kind, value)) = line.split_first() else {
            continue;
        };
        match *kind {
            ALLOWED => allowed.push(String::from_utf8_lossy(value).into_owned()),
            URI => uri = Uri::try_from(value).unwrap_or_default(),
            MAX_BEARER => max = value.len(),
            kind => {
                let name = HeaderName::from_static(HEADERS[usize::from(kind) % HEADERS.len()]);
                if let Ok(value) = HeaderValue::from_bytes(value) {
                    headers.append(name, value);
                }
            }
        }
    }
    let mut accepted = false;
    if let Some(id) = kxed::fuzz_entry::request_id(&headers) {
        assert!((1..=128).contains(&id.len()));
        assert!(id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:/+=@-".contains(&byte)));
        assert_eq!(
            headers.get("x-request-id").map(HeaderValue::as_bytes),
            Some(id.as_bytes())
        );
        accepted = true;
    }
    if let Some((trace, parent)) = kxed::fuzz_entry::trace_parent(&headers) {
        assert!(trace != [0; 16] && parent != [0; 8]);
        let value = headers["traceparent"]
            .to_str()
            .expect("an accepted traceparent is text");
        assert!(value
            .trim()
            .starts_with(&format!("00-{}-{}-", hex(&trace), hex(&parent))));
        accepted = true;
    }
    if let Ok(Some(token)) = kxed_plugin_auth::fuzz_entry::bearer(&headers, max) {
        assert!(!token.is_empty() && token.len() <= max);
        assert!(!token.bytes().any(|byte| byte.is_ascii_whitespace()));
        accepted = true;
    }
    if let Some(origin) = headers.get("origin") {
        accepted |= kxed_plugin_security::fuzz_entry::same_origin(origin, &headers, &uri);
        let listed = kxed_plugin_security::fuzz_entry::listed(origin, &allowed);
        let exact = allowed
            .iter()
            .any(|candidate| candidate.as_bytes() == origin.as_bytes());
        assert_eq!(listed, exact);
    }
    accepted
}

/// 接受的路径以 `/` 开头、斜杠数与输入相同、没有点段与中间空段。不含 `%` 的结果再规范化不变；
/// 含 `%` 的结果来自 `%25`，再解码一次会得到别的路径，不要求幂等。
pub fn canonical_path(data: &[u8]) -> bool {
    let Ok(raw) = std::str::from_utf8(data) else {
        return false;
    };
    let Some(path) = kxed_core::canonical_path(raw) else {
        return false;
    };
    assert!(path.starts_with('/'));
    let slashes = |text: &str| text.bytes().filter(|byte| *byte == b'/').count();
    assert_eq!(slashes(&path), slashes(raw));
    let segments: Vec<&str> = path[1..].split('/').collect();
    let (last, inner) = segments.split_last().expect("split yields one segment");
    assert!(!matches!(*last, "." | ".."));
    assert!(inner
        .iter()
        .all(|segment| !matches!(*segment, "" | "." | "..")));
    if !path.contains('%') {
        assert_eq!(kxed_core::canonical_path(&path).as_deref(), Some(&*path));
    }
    true
}

const FORWARDED_HEADERS: [&str; 3] = ["x-forwarded-for", "x-real-ip", "forwarded"];

/// 每行首字节对 3 取余选 `X-Forwarded-For`、`X-Real-IP` 或 `Forwarded`，其余字节是值。
/// 三个 header 合计超过预算时取不到来源；有 `X-Forwarded-For` 时结果只由最后一个值的最右一项决定。
pub fn forwarded_headers(data: &[u8]) -> bool {
    let headers = forwarded_map(data);
    let client = kxed_core::forwarded_client(&headers);
    let total: usize = FORWARDED_HEADERS
        .iter()
        .flat_map(|name| headers.get_all(*name))
        .map(|value| value.as_bytes().len())
        .sum();
    if total > kxed_core::MAX_FORWARDED_HEADER_BYTES {
        assert_eq!(client, None);
        return false;
    }
    if let Some(last) = headers.get_all("x-forwarded-for").iter().next_back() {
        let rightmost = last
            .to_str()
            .ok()
            .and_then(|value| value.rsplit(',').next())
            .and_then(|item| item.trim().parse().ok());
        assert_eq!(client, rightmost);
    }
    client.is_some()
}

fn forwarded_map(data: &[u8]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for line in data.split(|byte| *byte == b'\n') {
        let Some((kind, value)) = line.split_first() else {
            continue;
        };
        let name = HeaderName::from_static(FORWARDED_HEADERS[usize::from(*kind) % 3]);
        if let Ok(value) = HeaderValue::from_bytes(value) {
            headers.append(name, value);
        }
    }
    headers
}

/// 首字节第 n 位为 1 时 `10.n.0.0/16` 是可信代理，其余字节同 `forwarded_headers`。没有可信网段时与单层解析一致；
/// 取到可信地址时整条 `X-Forwarded-For` 链都可信。
pub fn forwarded_chain(data: &[u8]) -> bool {
    let Some((mask, rest)) = data.split_first() else {
        return false;
    };
    let trusted = |ip: IpAddr| match ip {
        IpAddr::V4(v4) => {
            v4.octets()[0] == 10 && v4.octets()[1] < 8 && mask >> v4.octets()[1] & 1 == 1
        }
        IpAddr::V6(_) => false,
    };
    let headers = forwarded_map(rest);
    let client = kxed_core::forwarded_client_through(&headers, trusted);
    if *mask == 0 {
        assert_eq!(client, kxed_core::forwarded_client(&headers));
    }
    if client.is_some_and(|ip| trusted(ip.to_canonical()))
        && headers.contains_key("x-forwarded-for")
    {
        let items = headers
            .get_all("x-forwarded-for")
            .iter()
            .flat_map(|value| value.to_str().unwrap().split(','));
        assert!(items
            .map(|item| item.trim().parse::<IpAddr>().unwrap())
            .all(|ip| trusted(ip.to_canonical())));
    }
    client.is_some()
}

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
    vec![
        ("tcp_length_prefix", stream),
        ("grpc_message_limit", grpc),
        ("grpc_message_limit", oversized),
        ("http_headers", http),
        ("canonical_path", b"/a/b%20c".to_vec()),
        ("canonical_path", b"/static/app.js".to_vec()),
        (
            "channel_request",
            br#"{"type":"subscribe","topic":"orders.42","resume":true}"#.to_vec(),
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
    ]
}
