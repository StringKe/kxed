//! 维护放行：`/_kxed/maintenance/<secret>` 签发 cookie，带 cookie 的请求照常进入应用。
//! cookie 值是由 secret 派生的 keyed hash，不含 secret 本身；换 secret 后旧 cookie 自然失效。

use axum::http::header::{COOKIE, LOCATION, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

/// 放行路径的固定前缀，后接 `./app down --secret` 的值。
pub(crate) const BYPASS_PREFIX: &str = "/_kxed/maintenance/";
pub(crate) const BYPASS_COOKIE: &str = "kxed_maintenance";
pub(crate) const MIN_SECRET_BYTES: usize = 16;
pub(crate) const MAX_SECRET_BYTES: usize = 128;
const COOKIE_CONTEXT: &str = "kxed 2026-10 maintenance bypass cookie";

/// 一次维护的放行凭据，在读到维护状态时算好，请求路径只做比较。
#[derive(Debug)]
pub(crate) struct Bypass {
    secret: blake3::Hash,
    cookie: blake3::Hash,
}

impl Bypass {
    pub(crate) fn new(secret: &str) -> Self {
        let key = blake3::derive_key(COOKIE_CONTEXT, secret.as_bytes());
        Self {
            secret: blake3::hash(secret.as_bytes()),
            cookie: blake3::keyed_hash(&key, b"bypass"),
        }
    }

    /// 路径是不是带着正确 secret 的放行入口；`blake3::Hash` 的比较是常量时间。
    pub(crate) fn opens(&self, path: &str) -> bool {
        path.strip_prefix(BYPASS_PREFIX)
            .is_some_and(|secret| blake3::hash(secret.as_bytes()) == self.secret)
    }

    pub(crate) fn admits(&self, headers: &HeaderMap) -> bool {
        headers
            .get_all(COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .filter(|(name, _)| *name == BYPASS_COOKIE)
            .filter_map(|(_, value)| blake3::Hash::from_hex(value).ok())
            .any(|value| value == self.cookie)
    }

    /// 302 回到首页并写入 cookie；cookie 不设过期，`./app up` 之后它不再有意义，换 secret 即作废。
    pub(crate) fn grant(&self) -> Response {
        let cookie = format!(
            "{BYPASS_COOKIE}={}; Path=/; HttpOnly; SameSite=Lax",
            self.cookie.to_hex()
        );
        let mut response = StatusCode::FOUND.into_response();
        let headers = response.headers_mut();
        headers.insert(LOCATION, HeaderValue::from_static("/"));
        if let Ok(cookie) = HeaderValue::try_from(cookie) {
            headers.insert(SET_COOKIE, cookie);
        }
        response
    }
}

/// `./app down --secret` 的取值规则：放行入口在 Security 限流之外，secret 要足够长，且不需要 URL 编码。
pub(crate) fn check_secret(secret: &str) -> Result<(), String> {
    let allowed = secret
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
    if (MIN_SECRET_BYTES..=MAX_SECRET_BYTES).contains(&secret.len()) && allowed {
        return Ok(());
    }
    Err(format!(
        "--secret must be {MIN_SECRET_BYTES} to {MAX_SECRET_BYTES} characters of A-Z, a-z, 0-9, - and _"
    ))
}

/// fuzz 入口：任意字节当作 Cookie 头与请求路径，返回是否被放行。
#[cfg(feature = "fuzz")]
pub(crate) fn fuzz_bypass(data: &[u8]) -> bool {
    let bypass = Bypass::new("fuzz-maintenance-secret");
    let mut headers = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_bytes(data) {
        headers.insert(COOKIE, value);
    }
    let path = String::from_utf8_lossy(data);
    bypass.admits(&headers) || bypass.opens(&path)
}
