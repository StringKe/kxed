use crate::session::config::cookie::CookieSpec;
use crate::session::cookie_keys::CookieSessionKeys;
use cookie::Cookie;
use kxed_core::crypto::Crypto;
use kxed_core::http::header::COOKIE;
use kxed_core::http::{HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{self, Write};
use time::OffsetDateTime;
use tower_sessions_core::Expiry;
use tower_sessions_core::session::Id;

const PAYLOAD_VERSION: u8 = 1;
const COOKIE_SESSION_DOMAIN: &str = "kxed cookie session v1:";
pub(crate) const MAX_COOKIE_VALUE_BYTES: usize = 3_800;
pub(crate) const MAX_SET_COOKIE_BYTES: usize = 4_096;

/// Cookie-Session 线缆载荷（未压缩，防 CRIME/BREACH）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct CookiePayload {
    pub(crate) v: u8,
    pub(crate) id: Id,
    pub(crate) exp: i64,
    pub(crate) created: i64,
    pub(crate) data: HashMap<String, Value>,
}

impl CookiePayload {
    pub(crate) fn new(id: Id, exp: i64, created: i64, data: HashMap<String, Value>) -> Self {
        Self {
            v: PAYLOAD_VERSION,
            id,
            exp,
            created,
            data,
        }
    }
}

pub(crate) struct UnsealedPayload {
    pub(crate) payload: CookiePayload,
    pub(crate) reissue: bool,
}

#[derive(Debug)]
pub(crate) enum SealError {
    TooLarge,
    Crypto(String),
}

/// 复用 `kxed_core::crypto::Crypto` 的 AEAD（AES-256-GCM）加解密器，AAD 绑定域前缀与 Cookie 名。
#[derive(Clone)]
pub(crate) struct CookieSessionCipher {
    current: Crypto,
    previous: Vec<Crypto>,
}

impl CookieSessionCipher {
    pub(crate) fn new(keys: CookieSessionKeys) -> Self {
        let current = Crypto::new(keys.current);
        let previous = keys.previous.into_iter().map(Crypto::new).collect();
        Self { current, previous }
    }

    pub(crate) fn seal(
        &self,
        cookie_name: &str,
        payload: &CookiePayload,
        max_record_bytes: usize,
    ) -> Result<String, SealError> {
        let mut writer = LimitWriter::new(max_record_bytes);
        if serde_json::to_writer(&mut writer, payload).is_err() {
            return Err(SealError::TooLarge);
        }
        let purpose = domain_purpose(cookie_name);
        let token = self
            .current
            .encrypt(&purpose, &writer.buffer)
            .map_err(|error| SealError::Crypto(error.to_string()))?;
        if token.len() > MAX_COOKIE_VALUE_BYTES {
            return Err(SealError::TooLarge);
        }
        Ok(token)
    }

    pub(crate) fn unseal(
        &self,
        cookie_name: &str,
        token: &str,
        now_unix: i64,
    ) -> Option<UnsealedPayload> {
        if token.is_empty() || token.len() > MAX_COOKIE_VALUE_BYTES {
            return None;
        }
        let purpose = domain_purpose(cookie_name);
        let (plaintext, reissue) = if let Ok(bytes) = self.current.decrypt(&purpose, token) {
            (bytes, false)
        } else {
            let bytes = self
                .previous
                .iter()
                .find_map(|crypto| crypto.decrypt(&purpose, token).ok())?;
            (bytes, true)
        };
        let payload: CookiePayload = serde_json::from_slice(&plaintext).ok()?;
        if payload.v != PAYLOAD_VERSION || payload.exp <= now_unix {
            return None;
        }
        Some(UnsealedPayload { payload, reissue })
    }
}

pub(crate) fn extract_cookie_value(headers: &HeaderMap, cookie_name: &str) -> Option<String> {
    let mut matched = None;
    for header in headers.get_all(COOKIE) {
        for raw_pair in header.as_bytes().split(|&b| b == b';') {
            let Ok(pair) = std::str::from_utf8(raw_pair) else {
                continue;
            };
            if let Ok(cookie) = Cookie::parse_encoded(pair.trim().to_owned())
                && cookie.name() == cookie_name
            {
                matched = Some(cookie.value().to_owned());
            }
        }
    }
    matched
}

pub(crate) fn build_set_cookie(
    spec: &CookieSpec,
    value: String,
    expiry: Option<Expiry>,
) -> Result<HeaderValue, SealError> {
    let mut builder = Cookie::build((spec.name.clone(), value))
        .http_only(spec.http_only)
        .same_site(spec.same_site.into_cookie())
        .secure(spec.secure)
        .path(spec.path.clone());
    if spec.partitioned {
        builder = builder.partitioned(true);
    }
    builder = match expiry {
        Some(Expiry::OnInactivity(duration)) => builder.max_age(duration),
        Some(Expiry::AtDateTime(at)) => {
            let remaining = (at - OffsetDateTime::now_utc()).max(time::Duration::ZERO);
            builder.max_age(remaining)
        }
        Some(Expiry::OnSessionEnd) | None => builder,
    };
    if let Some(domain) = &spec.domain {
        builder = builder.domain(domain.clone());
    }
    let encoded = builder.build().to_string();
    if encoded.len() > MAX_SET_COOKIE_BYTES {
        return Err(SealError::TooLarge);
    }
    HeaderValue::from_str(&encoded).map_err(|error| SealError::Crypto(error.to_string()))
}

pub(crate) fn build_clear_cookie(spec: &CookieSpec) -> Option<HeaderValue> {
    let mut builder = Cookie::build((spec.name.clone(), String::new()))
        .http_only(spec.http_only)
        .same_site(spec.same_site.into_cookie())
        .secure(spec.secure)
        .path(spec.path.clone())
        .max_age(time::Duration::ZERO);
    if spec.partitioned {
        builder = builder.partitioned(true);
    }
    if let Some(domain) = &spec.domain {
        builder = builder.domain(domain.clone());
    }
    HeaderValue::from_str(&builder.build().to_string()).ok()
}

fn domain_purpose(cookie_name: &str) -> String {
    format!("{COOKIE_SESSION_DOMAIN}{cookie_name}")
}

struct LimitWriter {
    buffer: Vec<u8>,
    limit: usize,
}

impl LimitWriter {
    fn new(limit: usize) -> Self {
        Self {
            buffer: Vec::new(),
            limit,
        }
    }
}

impl Write for LimitWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if buffer.len() > self.limit.saturating_sub(self.buffer.len()) {
            return Err(io::Error::other("cookie session record boundary exceeded"));
        }
        self.buffer.extend_from_slice(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
