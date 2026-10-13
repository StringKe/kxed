//! 维护放行：`/_kxed/maintenance/<secret>` 签发 cookie，带 cookie 的请求照常进入应用。
//! cookie 值是由 secret 派生的 token，控制行只存 token 的 hash；换 secret 后旧 cookie 自然失效。

use axum::http::header::{COOKIE, LOCATION, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use kxed_task::Maintenance;

/// 放行路径的固定前缀，后接 `./app down --secret` 的值。
pub(crate) const BYPASS_PREFIX: &str = "/_kxed/maintenance/";
pub(crate) const BYPASS_COOKIE: &str = "kxed_maintenance";

/// 一次维护的放行凭据，请求路径只做 hash 比较；`blake3::Hash` 的比较是常量时间。
#[derive(Debug)]
pub(crate) struct Bypass {
    digest: blake3::Hash,
    secure: bool,
}

impl Bypass {
    /// `secure` 为 false 只在 `app.url` 写明 `http://` 时出现，本地 http 开发的浏览器才收得下 cookie。
    pub(crate) fn new(digest: [u8; 32], secure: bool) -> Self {
        Self {
            digest: blake3::Hash::from_bytes(digest),
            secure,
        }
    }

    fn admits_token(&self, token: &[u8; 32]) -> bool {
        blake3::hash(token) == self.digest
    }

    /// 路径是带着正确 secret 的放行入口时返回要写进 cookie 的 token。
    pub(crate) fn opens(&self, path: &str) -> Option<[u8; 32]> {
        let secret = path.strip_prefix(BYPASS_PREFIX)?;
        let token = Maintenance::bypass_token(secret);
        self.admits_token(&token).then_some(token)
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
            .any(|value| self.admits_token(value.as_bytes()))
    }

    /// 302 回到首页并写入 cookie；cookie 不设过期，`./app up` 之后它不再有意义，换 secret 即作废。
    pub(crate) fn grant(&self, token: [u8; 32]) -> Response {
        let secure = if self.secure { "; Secure" } else { "" };
        let cookie = format!(
            "{BYPASS_COOKIE}={}; Path=/; HttpOnly; SameSite=Lax{secure}",
            blake3::Hash::from_bytes(token).to_hex()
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

/// fuzz 入口：任意字节当作 Cookie 头与请求路径，返回是否被放行。
#[cfg(feature = "fuzz")]
pub(crate) fn fuzz_bypass(data: &[u8]) -> bool {
    let token = Maintenance::bypass_token("fuzz-maintenance-secret");
    let bypass = Bypass::new(*blake3::hash(&token).as_bytes(), true);
    let mut headers = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_bytes(data) {
        headers.insert(COOKIE, value);
    }
    let path = String::from_utf8_lossy(data);
    bypass.admits(&headers) || bypass.opens(&path).is_some()
}
