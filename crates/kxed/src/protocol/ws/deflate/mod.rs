//! RFC 7692 `permessage-deflate` 协商与服务端升级入口。
//! 未请求或参数不兼容时优雅降级为原 `axum::extract::WebSocketUpgrade`。

pub(crate) mod codec;
pub(crate) mod transport;

#[cfg(test)]
mod tests;

use super::is_websocket_upgrade;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::{FromRequestParts, WebSocketUpgrade};
use axum::http::header::{
    HeaderName, HeaderValue, CONNECTION, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY,
    SEC_WEBSOCKET_PROTOCOL, SEC_WEBSOCKET_VERSION, UPGRADE,
};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hyper::upgrade::OnUpgrade;
use hyper_util::rt::TokioIo;
use std::future::Future;
use std::sync::Arc;

pub(crate) const SEC_WEBSOCKET_EXTENSIONS: HeaderName =
    HeaderName::from_static("sec-websocket-extensions");
pub(crate) const NEGOTIATED_EXTENSION_HEADER: &str =
    "permessage-deflate; server_no_context_takeover; client_no_context_takeover";
const WS_GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

pub(crate) enum WsUpgrade {
    NotUpgrade,
    Plain(Box<WebSocketUpgrade>),
    Deflate(DeflateUpgrade),
    Rejected(Response),
}

pub(crate) struct DeflateUpgrade {
    sec_websocket_key: HeaderValue,
    requested_protocols: Vec<String>,
    selected_protocol: Option<Arc<str>>,
    on_upgrade: OnUpgrade,
    max_payload: usize,
}

impl DeflateUpgrade {
    pub(crate) fn protocols(mut self, protocols: Vec<&'static str>) -> Self {
        self.selected_protocol = self.requested_protocols.iter().find_map(|req| {
            protocols
                .iter()
                .find(|allowed| **allowed == req.as_str())
                .map(|allowed| Arc::<str>::from(*allowed))
        });
        self
    }

    pub(crate) fn selected_protocol(&self) -> Option<Arc<str>> {
        self.selected_protocol.clone()
    }

    pub(crate) fn max_payload(mut self, max_payload: usize) -> Self {
        self.max_payload = max_payload;
        self
    }

    pub(crate) fn on_upgrade<F, Fut>(self, callback: F) -> Response
    where
        F: FnOnce(transport::DeflateSink, transport::DeflateStream) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let accept = derive_accept_key(self.sec_websocket_key.as_bytes());
        let max_payload = self.max_payload;
        let on_upgrade = self.on_upgrade;
        tokio::spawn(async move {
            let Ok(upgraded) = on_upgrade.await else {
                return;
            };
            let (sink, stream) =
                transport::split_deflate_socket(TokioIo::new(upgraded), max_payload);
            callback(sink, stream).await;
        });

        let mut response = Response::builder()
            .status(StatusCode::SWITCHING_PROTOCOLS)
            .header(CONNECTION, HeaderValue::from_static("upgrade"))
            .header(UPGRADE, HeaderValue::from_static("websocket"))
            .header(
                SEC_WEBSOCKET_ACCEPT,
                HeaderValue::from_str(&accept).expect("base64 accept key is ASCII"),
            )
            .header(
                SEC_WEBSOCKET_EXTENSIONS,
                HeaderValue::from_static(NEGOTIATED_EXTENSION_HEADER),
            );
        if let Some(protocol) = self.selected_protocol {
            if let Ok(value) = HeaderValue::from_str(&protocol) {
                response = response.header(SEC_WEBSOCKET_PROTOCOL, value);
            }
        }
        response
            .body(axum::body::Body::empty())
            .expect("101 response builds")
    }
}

impl<S: Send + Sync> FromRequestParts<S> for WsUpgrade {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        if !is_websocket_upgrade(&parts.headers) {
            return Ok(Self::NotUpgrade);
        }
        if negotiate_deflate(&parts.headers) {
            if let Some(deflate) = try_extract_deflate(parts) {
                return Ok(Self::Deflate(deflate));
            }
        }
        match <WebSocketUpgrade as FromRequestParts<S>>::from_request_parts(parts, state).await {
            Ok(upgrade) => Ok(Self::Plain(Box::new(upgrade))),
            Err(rejection) => Ok(Self::Rejected(rejection_response(rejection))),
        }
    }
}

fn rejection_response(rejection: WebSocketUpgradeRejection) -> Response {
    rejection.into_response()
}

fn try_extract_deflate(parts: &mut Parts) -> Option<DeflateUpgrade> {
    if parts.method != Method::GET {
        return None;
    }
    if !header_contains_token(&parts.headers, &CONNECTION, "upgrade") {
        return None;
    }
    let version = parts.headers.get(SEC_WEBSOCKET_VERSION)?;
    if version.as_bytes() != b"13" {
        return None;
    }
    let key = parts.headers.get(SEC_WEBSOCKET_KEY)?.clone();
    if key.as_bytes().is_empty() {
        return None;
    }
    let on_upgrade = parts.extensions.remove::<OnUpgrade>()?;
    let requested_protocols = parts
        .headers
        .get_all(SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    Some(DeflateUpgrade {
        sec_websocket_key: key,
        requested_protocols,
        selected_protocol: None,
        on_upgrade,
        max_payload: super::MAX_WEBSOCKET_PAYLOAD,
    })
}

fn header_contains_token(headers: &HeaderMap, name: &HeaderName, token: &str) -> bool {
    headers
        .get_all(name)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|part| part.trim().eq_ignore_ascii_case(token))
}

/// 解析 `Sec-WebSocket-Extensions`：找到任一合法且与 15-bit no_context_takeover 兼容的 `permessage-deflate` offer 即返回 true。
pub(crate) fn negotiate_deflate(headers: &HeaderMap) -> bool {
    headers
        .get_all(SEC_WEBSOCKET_EXTENSIONS)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(offer_supports_deflate)
}

fn offer_supports_deflate(offer: &str) -> bool {
    let mut parts = offer.split(';').map(str::trim).filter(|s| !s.is_empty());
    let Some(name) = parts.next() else {
        return false;
    };
    if !name.eq_ignore_ascii_case("permessage-deflate") {
        return false;
    }
    let mut seen_server_no_ctx = false;
    let mut seen_client_no_ctx = false;
    let mut seen_server_bits = false;
    let mut seen_client_bits = false;
    for param in parts {
        let (key, value) = match param.split_once('=') {
            Some((k, v)) => (k.trim(), Some(v.trim().trim_matches('"'))),
            None => (param, None),
        };
        if key.eq_ignore_ascii_case("server_no_context_takeover") {
            if value.is_some() || seen_server_no_ctx {
                return false;
            }
            seen_server_no_ctx = true;
        } else if key.eq_ignore_ascii_case("client_no_context_takeover") {
            if value.is_some() || seen_client_no_ctx {
                return false;
            }
            seen_client_no_ctx = true;
        } else if key.eq_ignore_ascii_case("server_max_window_bits") {
            if seen_server_bits {
                return false;
            }
            seen_server_bits = true;
            // flate2 默认 15-bit 窗口：若客户端要求更小窗口则跳过该 offer，降级为不压缩以严格守 RFC 7692。
            if !matches!(value.and_then(|v| v.parse::<u8>().ok()), Some(15)) {
                return false;
            }
        } else if key.eq_ignore_ascii_case("client_max_window_bits") {
            if seen_client_bits {
                return false;
            }
            seen_client_bits = true;
            if let Some(raw) = value {
                if !matches!(raw.parse::<u8>().ok(), Some(8..=15)) {
                    return false;
                }
            }
        } else {
            return false;
        }
    }
    true
}

pub(crate) fn derive_accept_key(key: &[u8]) -> String {
    let mut input = Vec::with_capacity(key.len() + WS_GUID.len());
    input.extend_from_slice(key);
    input.extend_from_slice(WS_GUID);
    STANDARD.encode(sha1_digest(&input))
}

/// RFC 3174 SHA-1，仅用于 RFC 6455 `Sec-WebSocket-Accept` 握手摘要。
fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}
