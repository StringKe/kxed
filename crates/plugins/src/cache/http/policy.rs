use crate::cache::http::config::{ResponseCacheConfig, ResponseCacheQueryMode};
use axum::body::Body;
use axum::http::header::{
    AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, COOKIE, HOST, IF_NONE_MATCH, SET_COOKIE, VARY,
};
use axum::http::response::Parts;
use axum::http::{HeaderMap, Method, Request};
use kxed_core::{canonical_path, RequestContext};
use kxed_web_site::HostCaptures;

/// 经防投毒校验后提取出的可缓存请求规范化维度。
pub(crate) struct CacheableRequest {
    pub(crate) is_head: bool,
    pub(crate) host: String,
    pub(crate) path: String,
    pub(crate) query: Vec<(String, String)>,
    pub(crate) vary: Vec<(String, String)>,
    pub(crate) captures: Vec<(String, String)>,
    pub(crate) if_none_match: Vec<String>,
}

pub(crate) enum RequestDecision {
    Bypass,
    Cacheable(CacheableRequest),
}

/// 按安全红线判定请求是否允许参与匿名整页缓存，并提取规范化建键维度。
pub(crate) fn inspect_request(
    request: &Request<Body>,
    config: &ResponseCacheConfig,
) -> RequestDecision {
    let is_head = match *request.method() {
        Method::GET => false,
        Method::HEAD => true,
        _ => return RequestDecision::Bypass,
    };
    if let Some(ctx) = request.extensions().get::<RequestContext>() {
        if ctx.has_identity()
            || ctx.principal().is_some()
            || ctx.is_identity_unavailable()
            || ctx.identities().is_some()
        {
            return RequestDecision::Bypass;
        }
    }
    let headers = request.headers();
    if headers.contains_key(AUTHORIZATION) {
        return RequestDecision::Bypass;
    }
    if has_non_ignored_cookie(headers, config) {
        return RequestDecision::Bypass;
    }
    let Some(host) = normalized_host(request) else {
        return RequestDecision::Bypass;
    };
    let Some(path) = canonical_path(request.uri().path()).map(|value| value.into_owned()) else {
        return RequestDecision::Bypass;
    };
    let Some(query) = extract_query(request.uri().query(), config) else {
        return RequestDecision::Bypass;
    };
    let vary = config
        .vary_headers
        .iter()
        .map(|name| (name.as_str().to_owned(), joined_header(headers, name)))
        .collect();
    let captures = request
        .extensions()
        .get::<HostCaptures>()
        .map(|caps| {
            caps.iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect()
        })
        .unwrap_or_default();
    let if_none_match = headers
        .get_all(IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .map(str::to_owned)
        .collect();
    RequestDecision::Cacheable(CacheableRequest {
        is_head,
        host,
        path,
        query,
        vary,
        captures,
        if_none_match,
    })
}

/// 长度前缀分帧后经 blake3 哈希建键，避免分隔符注入与缓存键超长。
pub(crate) fn build_cache_key(
    config: &ResponseCacheConfig,
    global_generation: &str,
    tag_generations: &[(String, String)],
    request: &CacheableRequest,
) -> String {
    let mut hasher = blake3::Hasher::new();
    hash_field(&mut hasher, b"ns", config.namespace.as_bytes());
    hash_field(&mut hasher, b"gen", global_generation.as_bytes());
    for (tag, generation) in tag_generations {
        hash_field(&mut hasher, b"tk", tag.as_bytes());
        hash_field(&mut hasher, b"tg", generation.as_bytes());
    }
    // GET 与 HEAD 共享同一正文缓存，HEAD 命中时仅返回头与空体。
    hash_field(&mut hasher, b"method", b"GET");
    hash_field(&mut hasher, b"host", request.host.as_bytes());
    hash_field(&mut hasher, b"path", request.path.as_bytes());
    for (k, v) in &request.query {
        hash_field(&mut hasher, b"qk", k.as_bytes());
        hash_field(&mut hasher, b"qv", v.as_bytes());
    }
    for (k, v) in &request.vary {
        hash_field(&mut hasher, b"vh", k.as_bytes());
        hash_field(&mut hasher, b"vv", v.as_bytes());
    }
    for (k, v) in &request.captures {
        hash_field(&mut hasher, b"ck", k.as_bytes());
        hash_field(&mut hasher, b"cv", v.as_bytes());
    }
    format!("kxed:http_cache:v1:{}", hasher.finalize().to_hex())
}

/// 响应级安全红线：禁止缓存非允许状态码、含 `Set-Cookie`、含私密/禁存 `Cache-Control`、`Vary: *` 或事件流响应。
pub(crate) fn is_response_cacheable(parts: &Parts, config: &ResponseCacheConfig) -> bool {
    if !config.allowed_statuses.contains(&parts.status) {
        return false;
    }
    if parts.headers.contains_key(SET_COOKIE) {
        return false;
    }
    if has_private_cache_control(&parts.headers) {
        return false;
    }
    if has_wildcard_vary(&parts.headers) {
        return false;
    }
    if is_event_stream(&parts.headers) {
        return false;
    }
    true
}

/// 生成基于内容 blake3 摘要的强 ETag。
pub(crate) fn compute_strong_etag(body: &[u8]) -> String {
    let hash = blake3::hash(body);
    let hex = hash.to_hex();
    format!("\"{}\"", &hex.as_str()[..32])
}

/// RFC 9110 `If-None-Match` 弱比较：剥离 `W/` 前缀后比对带引号实体标签，或匹配 `*`。
pub(crate) fn matches_if_none_match(values: &[String], etag: &str) -> bool {
    let ours = etag.strip_prefix("W/").unwrap_or(etag);
    values.iter().any(|header| {
        header.split(',').map(str::trim).any(|candidate| {
            candidate == "*" || candidate.strip_prefix("W/").unwrap_or(candidate) == ours
        })
    })
}

fn has_non_ignored_cookie(headers: &HeaderMap, config: &ResponseCacheConfig) -> bool {
    for value in headers.get_all(COOKIE) {
        let Ok(raw) = value.to_str() else {
            return true;
        };
        for pair in raw.split(';') {
            let trimmed = pair.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((name, _)) = trimmed.split_once('=') else {
                return true;
            };
            let name = name.trim();
            if name.is_empty() || !config.ignored_cookies.contains(name) {
                return true;
            }
        }
    }
    false
}

/// 仅信任规范化 `Host` 头或 HTTP/2 `:authority`，严禁读取 `X-Forwarded-Host` 防投毒。
fn normalized_host(request: &Request<Body>) -> Option<String> {
    let mut resolved: Option<String> = None;
    for value in request.headers().get_all(HOST) {
        let raw = value.to_str().ok()?.trim();
        if raw.is_empty() || raw.bytes().any(|b| b <= 0x20 || b == 0x7f) {
            return None;
        }
        let normalized = raw.trim_end_matches('.').to_ascii_lowercase();
        match &resolved {
            Some(prev) if prev != &normalized => return None,
            None => resolved = Some(normalized),
            Some(_) => {}
        }
    }
    if let Some(host) = resolved {
        return Some(host);
    }
    let authority = request
        .uri()
        .authority()
        .map(|auth| auth.as_str().trim_end_matches('.').to_ascii_lowercase())
        .unwrap_or_default();
    Some(authority)
}

fn extract_query(
    raw_query: Option<&str>,
    config: &ResponseCacheConfig,
) -> Option<Vec<(String, String)>> {
    let Some(raw) = raw_query else {
        return Some(Vec::new());
    };
    if raw.is_empty() {
        return Some(Vec::new());
    }
    let mut kept = Vec::new();
    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if config.allowed_query_params.contains(key) {
            kept.push((key.to_owned(), value.to_owned()));
        } else if config.ignored_query_params.contains(key) {
            continue;
        } else {
            match config.query_mode {
                ResponseCacheQueryMode::BypassOnUnknown => return None,
                ResponseCacheQueryMode::IgnoreUnknown => continue,
            }
        }
    }
    kept.sort();
    Some(kept)
}

fn joined_header(headers: &HeaderMap, name: &axum::http::header::HeaderName) -> String {
    let mut values = Vec::new();
    for value in headers.get_all(name) {
        if let Ok(text) = value.to_str() {
            values.push(text.trim());
        }
    }
    values.join(", ")
}

fn has_private_cache_control(headers: &HeaderMap) -> bool {
    for value in headers.get_all(CACHE_CONTROL) {
        let Ok(raw) = value.to_str() else {
            return true;
        };
        for directive in raw.split(',') {
            let token = directive
                .split('=')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            if matches!(token.as_str(), "private" | "no-store" | "no-cache") {
                return true;
            }
        }
    }
    false
}

fn has_wildcard_vary(headers: &HeaderMap) -> bool {
    for value in headers.get_all(VARY) {
        let Ok(raw) = value.to_str() else {
            return true;
        };
        if raw.split(',').any(|token| token.trim() == "*") {
            return true;
        }
    }
    false
}

fn is_event_stream(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|raw| {
            raw.split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .eq_ignore_ascii_case("text/event-stream")
        })
}

fn hash_field(hasher: &mut blake3::Hasher, tag: &[u8], data: &[u8]) {
    hasher.update(tag);
    hasher.update(&(data.len() as u64).to_le_bytes());
    hasher.update(data);
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::auth::PrincipalUid;
    use kxed_core::plugin::AppState;
    use kxed_core::{GuardName, Identity, IdentitySet};
    use std::sync::Arc;

    fn get_request_with_context(ctx: RequestContext) -> Request<Body> {
        let mut req = Request::builder()
            .method(Method::GET)
            .uri("/api/private")
            .header(HOST, "example.test")
            .body(Body::empty())
            .unwrap();
        req.extensions_mut().insert(ctx);
        req
    }

    #[test]
    fn bypasses_authenticated_identity_without_authorization_or_cookie_headers() {
        let config = ResponseCacheConfig::default();
        let ctx = RequestContext::new("req-1", AppState::default());
        let guard = GuardName::new("api_key").unwrap();
        let identity = Identity::new(guard, "svc-a", "api_key")
            .unwrap()
            .with_tenant("tenant-a")
            .unwrap();
        ctx.set_identity(Arc::new(identity)).unwrap();

        let req = get_request_with_context(ctx);
        assert!(matches!(
            inspect_request(&req, &config),
            RequestDecision::Bypass
        ));
    }

    #[test]
    fn bypasses_explicit_principal_without_authorization_or_cookie_headers() {
        let config = ResponseCacheConfig::default();
        let ctx = RequestContext::new("req-2", AppState::default());
        ctx.set_principal(PrincipalUid::new("mtls", "client-a").unwrap())
            .unwrap();

        let req = get_request_with_context(ctx);
        assert!(matches!(
            inspect_request(&req, &config),
            RequestDecision::Bypass
        ));
    }

    #[test]
    fn bypasses_when_identity_store_is_unavailable() {
        let config = ResponseCacheConfig::default();
        let ctx = RequestContext::new("req-3", AppState::default());
        let guard = GuardName::new("api_key").unwrap();
        let mut identities = IdentitySet::new(Some(guard.clone()));
        identities.mark_unavailable(guard);
        ctx.set_identities(identities).unwrap();

        let req = get_request_with_context(ctx);
        assert!(matches!(
            inspect_request(&req, &config),
            RequestDecision::Bypass
        ));
    }

    #[test]
    fn allows_anonymous_request_with_blank_request_context() {
        let config = ResponseCacheConfig::default();
        let ctx = RequestContext::new("req-4", AppState::default());

        let req = get_request_with_context(ctx);
        assert!(matches!(
            inspect_request(&req, &config),
            RequestDecision::Cacheable(_)
        ));
    }
}
