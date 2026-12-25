//! 统一 RFC 6455 WebSocket 握手与 RFC 7692 `permessage-deflate` 协商升级入口。
//! Plain 路径直连 `tokio-tungstenite 0.30`，Deflate 路径复用自研 `codec.rs`。

pub(crate) mod codec;
pub(crate) mod transport;

#[cfg(test)]
mod tests;

use super::is_websocket_upgrade;
use super::plain::{PlainSink, PlainStream, split_plain_socket};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hyper::upgrade::OnUpgrade;
use hyper_util::rt::TokioIo;
use kxed_core::http::extract::FromRequestParts;
use kxed_core::http::header::{HeaderName, HeaderValue};
use kxed_core::http::request::Parts;
use kxed_core::http::response::IntoResponse;
use kxed_core::http::ws::WsUpgrade as CoreWsUpgrade;
use kxed_core::http::{HeaderMap, Response, StatusCode};
use std::future::Future;
use std::sync::Arc;

pub(crate) const SEC_WEBSOCKET_EXTENSIONS: HeaderName =
    HeaderName::from_static("sec-websocket-extensions");
pub(crate) const NEGOTIATED_EXTENSION_HEADER: &str =
    "permessage-deflate; server_no_context_takeover; client_no_context_takeover";
const WS_GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

pub(crate) enum WsUpgrade {
    NotUpgrade,
    Plain(PlainUpgrade),
    Deflate(DeflateUpgrade),
    Rejected(Response),
}

pub(crate) struct PlainUpgrade {
    core: CoreWsUpgrade,
    on_upgrade: OnUpgrade,
    max_payload: usize,
}

impl PlainUpgrade {
    pub(crate) fn protocols(mut self, protocols: Vec<&'static str>) -> Self {
        self.core = self.core.protocols(protocols);
        self
    }

    pub(crate) fn selected_protocol(&self) -> Option<Arc<str>> {
        self.core.selected_protocol().map(Arc::<str>::from)
    }

    pub(crate) fn max_payload(mut self, max_payload: usize) -> Self {
        self.max_payload = max_payload;
        self
    }

    pub(crate) fn on_upgrade<F, Fut>(self, callback: F) -> Response
    where
        F: FnOnce(PlainSink, PlainStream) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let accept = derive_accept_key(self.core.sec_websocket_key().as_bytes());
        let max_payload = self.max_payload;
        let on_upgrade = self.on_upgrade;
        tokio::spawn(async move {
            let Ok(upgraded) = on_upgrade.await else {
                return;
            };
            let (sink, stream) = split_plain_socket(upgraded, max_payload).await;
            callback(sink, stream).await;
        });
        self.core.accept_response(&accept)
    }
}

pub(crate) struct DeflateUpgrade {
    core: CoreWsUpgrade,
    on_upgrade: OnUpgrade,
    max_payload: usize,
}

impl DeflateUpgrade {
    pub(crate) fn protocols(mut self, protocols: Vec<&'static str>) -> Self {
        self.core = self.core.protocols(protocols);
        self
    }

    pub(crate) fn selected_protocol(&self) -> Option<Arc<str>> {
        self.core.selected_protocol().map(Arc::<str>::from)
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
        let accept = derive_accept_key(self.core.sec_websocket_key().as_bytes());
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

        let mut response = self.core.accept_response(&accept);
        response.headers_mut().insert(
            SEC_WEBSOCKET_EXTENSIONS,
            HeaderValue::from_static(NEGOTIATED_EXTENSION_HEADER),
        );
        response
    }
}

impl<S: Send + Sync> FromRequestParts<S> for WsUpgrade {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        if !is_websocket_upgrade(&parts.headers) {
            return Ok(Self::NotUpgrade);
        }
        let core = match CoreWsUpgrade::from_request_parts(parts, state).await {
            Ok(upgrade) => upgrade,
            Err(err) => return Ok(Self::Rejected(err.into_response())),
        };
        let Some(on_upgrade) = parts.extensions.remove::<OnUpgrade>() else {
            return Ok(Self::Rejected(
                (
                    StatusCode::UPGRADE_REQUIRED,
                    "connection is not upgradeable",
                )
                    .into_response(),
            ));
        };
        if negotiate_deflate(&parts.headers) {
            return Ok(Self::Deflate(DeflateUpgrade {
                core,
                on_upgrade,
                max_payload: super::MAX_WEBSOCKET_PAYLOAD,
            }));
        }
        Ok(Self::Plain(PlainUpgrade {
            core,
            on_upgrade,
            max_payload: super::MAX_WEBSOCKET_PAYLOAD,
        }))
    }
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
            if let Some(raw) = value
                && !matches!(raw.parse::<u8>().ok(), Some(8..=15))
            {
                return false;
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
