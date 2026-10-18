//! 维护放行：`/_kxed/maintenance/<secret>` 签发 cookie，带 cookie 的请求照常进入应用。
//! cookie 值是由 secret 派生的 token，控制行只存 token 的 hash；换 secret 后旧 cookie 自然失效。

use axum::http::header::{COOKIE, LOCATION, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use kxed_task::Maintenance;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 放行路径的固定前缀，后接 `./app down` 输出或读入的口令。
pub(crate) const BYPASS_PREFIX: &str = "/_kxed/maintenance/";
pub(crate) const BYPASS_COOKIE: &str = "kxed_maintenance";
/// 一个来源（IPv4 地址或 IPv6 /64）在一个窗口内允许的错误口令次数，超过后这个来源的入口请求到窗口结束回 429；
/// 只锁出错的来源，别处的正确口令照常放行。
pub(crate) const MAX_FAILED_OPENS: u32 = 10;
/// 一个进程在一个窗口内全部来源合计的错误次数上限，也是计数表的条目上限；满额后全部来源到窗口结束回 429。
pub(crate) const MAX_FAILED_OPENS_TOTAL: u32 = 1_000;
pub(crate) const FAILED_OPEN_WINDOW: Duration = Duration::from_secs(60);

/// 放行入口的一次请求结果。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Open {
    /// 不是放行入口，按普通请求处理。
    NotEntry,
    /// 口令正确，值是要写进 cookie 的 token。
    Granted([u8; 32]),
    /// 口令错误，按普通维护请求回 503。
    Refused,
    /// 这个来源或全部来源合计在窗口内的错误次数已满，值是到窗口结束的时长。
    Throttled(Duration),
}

/// 一个窗口内的错误口令计数；没有连接信息的请求（`None`）共用一个来源。
#[derive(Debug)]
struct Failures {
    started: Instant,
    total: u32,
    by_source: HashMap<Option<IpAddr>, u32>,
}

impl Failures {
    fn new(started: Instant) -> Self {
        Self {
            started,
            total: 0,
            by_source: HashMap::new(),
        }
    }

    fn exhausted(&self, source: &Option<IpAddr>) -> bool {
        self.total >= MAX_FAILED_OPENS_TOTAL
            || self
                .by_source
                .get(source)
                .is_some_and(|count| *count >= MAX_FAILED_OPENS)
    }
}

/// 一次维护的放行凭据，请求路径只做 hash 比较；`blake3::Hash` 的比较是常量时间。
#[derive(Debug)]
pub(crate) struct Bypass {
    digest: blake3::Hash,
    secure: bool,
    failures: Mutex<Failures>,
}

impl Bypass {
    /// `secure` 为 false 只在 `app.url` 写明 `http://` 时出现，本地 http 开发的浏览器才收得下 cookie。
    pub(crate) fn new(digest: [u8; 32], secure: bool) -> Self {
        Self {
            digest: blake3::Hash::from_bytes(digest),
            secure,
            failures: Mutex::new(Failures::new(Instant::now())),
        }
    }

    fn admits_token(&self, token: &[u8; 32]) -> bool {
        blake3::hash(token) == self.digest
    }

    /// 放行入口先查窗口内这个来源与全部来源合计的错误次数，再比对口令；错误口令计入窗口。
    /// `source` 是请求的客户端地址，按 [`kxed_core::source_prefix`] 归并后计数。
    pub(crate) fn opens(&self, path: &str, source: Option<IpAddr>) -> Open {
        let Some(secret) = path.strip_prefix(BYPASS_PREFIX) else {
            return Open::NotEntry;
        };
        let source = source.map(kxed_core::source_prefix);
        let now = Instant::now();
        let mut failures = self
            .failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let elapsed = now.saturating_duration_since(failures.started);
        if elapsed >= FAILED_OPEN_WINDOW {
            *failures = Failures::new(now);
        } else if failures.exhausted(&source) {
            return Open::Throttled(FAILED_OPEN_WINDOW - elapsed);
        }
        let token = Maintenance::bypass_token(secret);
        if self.admits_token(&token) {
            return Open::Granted(token);
        }
        failures.total += 1;
        *failures.by_source.entry(source).or_default() += 1;
        Open::Refused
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
    bypass.admits(&headers) || matches!(bypass.opens(&path, None), Open::Granted(_))
}
