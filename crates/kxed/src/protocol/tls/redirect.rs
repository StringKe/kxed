use axum::body::Body;
use axum::http::header::{CONTENT_TYPE, HOST, LOCATION};
use axum::http::{HeaderValue, Method, Request, Response, StatusCode};
use axum::Router;
use kxed_core::parse_authority;
use parking_lot::RwLock;
use std::collections::BTreeMap;
use std::sync::Arc;

const ACME_CHALLENGE_PREFIX: &str = "/.well-known/acme-challenge/";
const TEXT_PLAIN: &str = "text/plain; charset=utf-8";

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

/// 伴生明文 HTTP 监听路由：优先应答 ACME HTTP-01，其余 `GET`/`HEAD` 严格校验 Host 后 308 跳转 HTTPS，非 `GET`/`HEAD` 返回 400。
pub(crate) fn router(https_port: u16, challenges: AcmeChallengeStore) -> Router {
    Router::new().fallback(move |req: Request<Body>| {
        let challenges = challenges.clone();
        async move { handle_request(req, https_port, &challenges) }
    })
}

pub(super) fn handle_request(
    req: Request<Body>,
    https_port: u16,
    challenges: &AcmeChallengeStore,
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
