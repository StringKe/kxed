//! 进程边界上的入站解析：业务 TCP 的长度前缀切帧，以及 HTTP 请求头里的 request id、
//! traceparent、Bearer 凭据与 Origin。

use bytes::{Bytes, BytesMut};
use kxed::axum::http::{HeaderMap, HeaderName, HeaderValue, Uri};
use kxed::{LengthPrefixTcpFramer, TcpFramer, MAX_TCP_PAYLOAD};

/// 把 `chunks` 依次追加进同一个缓冲并尽量切帧，返回切出的帧与是否以错误结束。
fn frames<'a>(chunks: impl IntoIterator<Item = &'a [u8]>) -> (Vec<Bytes>, bool) {
    let mut decoder = LengthPrefixTcpFramer.decoder();
    let mut buffer = BytesMut::new();
    let mut frames = Vec::new();
    for chunk in chunks {
        buffer.extend_from_slice(chunk);
        loop {
            match decoder.decode(&mut buffer) {
                Ok(Some(frame)) => frames.push(frame),
                Ok(None) => break,
                Err(_) => return (frames, true),
            }
        }
    }
    (frames, false)
}

/// 首字节是分段数 n，随后 n 个 u16 LE 分段长度，其余是字节流。同一字节流不论怎么分段到达，
/// 切出的帧与结局都相同；每帧不超过上限，重编码得到原字节。
pub fn tcp_length_prefix(data: &[u8]) -> bool {
    let Some((count, rest)) = data.split_first() else {
        return false;
    };
    let Some((cuts, bytes)) = rest.split_at_checked(usize::from(*count) * 2) else {
        return false;
    };
    let whole = frames([bytes]);
    let mut remaining = bytes;
    let mut chunks = Vec::new();
    for cut in cuts.chunks_exact(2) {
        let cut = usize::from(u16::from_le_bytes([cut[0], cut[1]]));
        let (head, tail) = remaining.split_at(cut.min(remaining.len()));
        chunks.push(head);
        remaining = tail;
    }
    chunks.push(remaining);
    assert_eq!(
        frames(chunks),
        whole,
        "segmentation changed the decoded frames"
    );
    let mut encoded = BytesMut::new();
    for frame in &whole.0 {
        assert!(frame.len() <= MAX_TCP_PAYLOAD);
        LengthPrefixTcpFramer
            .encode(frame, &mut encoded)
            .expect("a decoded frame re-encodes");
    }
    assert!(bytes.starts_with(&encoded));
    !whole.0.is_empty()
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
    vec![("tcp_length_prefix", stream), ("http_headers", http)]
}
