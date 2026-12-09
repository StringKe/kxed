use axum::body::Body;
use axum::http::header::{CONTENT_TYPE, HOST, LOCATION};
use axum::http::{HeaderValue, Method, Request, Response, StatusCode};
use axum::Router;
use kxed_core::parse_authority;
use parking_lot::RwLock;
use std::collections::BTreeMap;
use std::net::Ipv6Addr;
use std::sync::Arc;

const ACME_CHALLENGE_PREFIX: &str = "/.well-known/acme-challenge/";
const TEXT_PLAIN: &str = "text/plain; charset=utf-8";

#[derive(Clone, Debug, PartialEq, Eq)]
enum RedirectHostPattern {
    Exact(String),
    Suffix(String),
}

/// 伴生明文 HTTP->HTTPS 重定向监听的主机白名单：由 `security.trusted_hosts` 与 TLS 配置域名合并生成。
/// 白名单为空时一律 fail-closed 拒绝 308 跳转，阻断 Host Header Injection 开放重定向与缓存投毒。
#[derive(Clone, Default, Debug)]
pub(crate) struct RedirectHostAllowlist {
    patterns: Arc<[RedirectHostPattern]>,
}

impl RedirectHostAllowlist {
    pub(crate) fn from_entries<I, S>(entries: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut patterns = Vec::new();
        for entry in entries {
            if let Some(pattern) = parse_host_pattern(entry.as_ref()) {
                if !patterns.contains(&pattern) {
                    patterns.push(pattern);
                }
            }
        }
        Self {
            patterns: Arc::from(patterns),
        }
    }

    pub(crate) fn allows(&self, host: &str) -> bool {
        let normalized = host.trim_end_matches('.').to_ascii_lowercase();
        self.patterns.iter().any(|pattern| match pattern {
            RedirectHostPattern::Exact(exact) => normalized == *exact,
            RedirectHostPattern::Suffix(suffix) => {
                normalized.len() > suffix.len() && normalized.ends_with(suffix.as_str())
            }
        })
    }
}

fn parse_host_pattern(raw: &str) -> Option<RedirectHostPattern> {
    let trimmed = raw.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("*.") {
        if rest.is_empty() || rest.contains('*') || rest.contains('/') || rest.contains(':') {
            return None;
        }
        return Some(RedirectHostPattern::Suffix(format!(
            ".{}",
            rest.to_ascii_lowercase()
        )));
    }
    if trimmed.contains('*') || trimmed.contains('/') {
        return None;
    }
    if let Ok(addr) = trimmed.parse::<Ipv6Addr>() {
        return Some(RedirectHostPattern::Exact(format!("[{addr}]")));
    }
    if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let addr = inner.parse::<Ipv6Addr>().ok()?;
        return Some(RedirectHostPattern::Exact(format!("[{addr}]")));
    }
    if trimmed.contains(':') {
        return None;
    }
    Some(RedirectHostPattern::Exact(trimmed.to_ascii_lowercase()))
}

/// ACME HTTP-01 挑战令牌内存存储，由伴生明文 HTTP 监听与后台 ACME 续期任务共享。
#[derive(Clone, Default, Debug)]
pub(crate) struct AcmeChallengeStore {
    tokens: Arc<RwLock<BTreeMap<String, String>>>,
}

impl AcmeChallengeStore {
    #[cfg_attr(not(feature = "tls-acme"), allow(dead_code))]
    pub(crate) fn insert(&self, token: String, key_authorization: String) {
        self.tokens.write().insert(token, key_authorization);
    }

    #[cfg_attr(not(feature = "tls-acme"), allow(dead_code))]
    pub(crate) fn remove(&self, token: &str) {
        self.tokens.write().remove(token);
    }

    pub(crate) fn get(&self, token: &str) -> Option<String> {
        self.tokens.read().get(token).cloned()
    }
}

/// 伴生明文 HTTP 监听路由：优先应答 ACME HTTP-01，其余 `GET`/`HEAD` 严格校验 Host 命中白名单后 308 跳转 HTTPS，非 `GET`/`HEAD` 或未授权 Host 返回 400。
pub(crate) fn router(
    https_port: u16,
    challenges: AcmeChallengeStore,
    allowed_hosts: RedirectHostAllowlist,
) -> Router {
    Router::new().fallback(move |req: Request<Body>| {
        let challenges = challenges.clone();
        let allowed_hosts = allowed_hosts.clone();
        async move { handle_request(req, https_port, &challenges, &allowed_hosts) }
    })
}

pub(super) fn handle_request(
    req: Request<Body>,
    https_port: u16,
    challenges: &AcmeChallengeStore,
    allowed_hosts: &RedirectHostAllowlist,
) -> Response<Body> {
    if req.method() == Method::GET {
        if let Some(token) = req.uri().path().strip_prefix(ACME_CHALLENGE_PREFIX) {
            return handle_acme_challenge(token, challenges);
        }
    }
    if req.method() != Method::GET && req.method() != Method::HEAD {
        return plain_response(StatusCode::BAD_REQUEST, "http_https_required");
    }
    let Some(host) = extract_valid_host(&req) else {
        return plain_response(StatusCode::BAD_REQUEST, "invalid_host");
    };
    if !allowed_hosts.allows(&host) {
        return plain_response(StatusCode::BAD_REQUEST, "untrusted_host");
    }
    let path_and_query = req
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or("/");
    if !path_and_query.starts_with('/') {
        return plain_response(StatusCode::BAD_REQUEST, "invalid_target");
    }
    let location = if https_port == 443 {
        format!("https://{host}{path_and_query}")
    } else {
        format!("https://{host}:{https_port}{path_and_query}")
    };
    let Ok(header_value) = HeaderValue::from_str(&location) else {
        return plain_response(StatusCode::BAD_REQUEST, "invalid_redirect_location");
    };
    Response::builder()
        .status(StatusCode::PERMANENT_REDIRECT)
        .header(LOCATION, header_value)
        .body(Body::empty())
        .unwrap_or_else(|_| plain_response(StatusCode::INTERNAL_SERVER_ERROR, "redirect_error"))
}

fn handle_acme_challenge(token: &str, challenges: &AcmeChallengeStore) -> Response<Body> {
    if token.is_empty() || token.contains('/') {
        return plain_response(StatusCode::NOT_FOUND, "not_found");
    }
    match challenges.get(token) {
        Some(key_auth) => plain_response(StatusCode::OK, &key_auth),
        None => plain_response(StatusCode::NOT_FOUND, "not_found"),
    }
}

fn extract_valid_host(req: &Request<Body>) -> Option<String> {
    let mut headers = req.headers().get_all(HOST).iter();
    let first = headers.next();
    if headers.next().is_some() {
        return None;
    }
    let raw = match first {
        Some(value) => value.to_str().ok()?,
        None => req.uri().authority()?.as_str(),
    };
    let (host, _port) = parse_authority(raw).ok()?;
    Some(host)
}

fn plain_response(status: StatusCode, body: &str) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, HeaderValue::from_static(TEXT_PLAIN))
        .body(Body::from(body.to_owned()))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}
