use crate::server::IMMUTABLE_MATCH;
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{ACCEPT, LOCATION};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use glob::Pattern;
use std::collections::HashMap;

/// 按 `host` 与最长 `route` 前缀（路径段边界）索引所有 SPA，命中后绝不穿透到其他 SPA。
pub(super) struct SpaIndex<T> {
    host_groups: HashMap<String, Vec<(String, T)>>,
    default_group: Vec<(String, T)>,
}

impl<T> SpaIndex<T> {
    pub(super) fn build(entries: Vec<(Option<String>, String, T)>) -> Self {
        let mut host_groups: HashMap<String, Vec<(String, T)>> = HashMap::new();
        let mut default_group: Vec<(String, T)> = Vec::new();
        for (host, route, entry) in entries {
            match host {
                Some(host) => host_groups.entry(host).or_default().push((route, entry)),
                None => default_group.push((route, entry)),
            }
        }
        for group in host_groups.values_mut() {
            sort_by_longest_route(group);
        }
        sort_by_longest_route(&mut default_group);
        Self {
            host_groups,
            default_group,
        }
    }

    pub(super) fn select<'a>(
        &'a self,
        req_host: Option<&str>,
        raw_path: &'a str,
    ) -> Option<(&'a T, &'a str)> {
        if let Some(group) = req_host.and_then(|host| self.host_groups.get(host)) {
            if let Some(matched) = match_group(group, raw_path) {
                return Some(matched);
            }
        }
        match_group(&self.default_group, raw_path)
    }
}

fn sort_by_longest_route<T>(group: &mut [(String, T)]) {
    group.sort_by(|(left, _), (right, _)| right.len().cmp(&left.len()).then(left.cmp(right)));
}

fn match_group<'a, T>(group: &'a [(String, T)], raw_path: &'a str) -> Option<(&'a T, &'a str)> {
    for (route, entry) in group {
        if let Some(rel_path) = strip_route_prefix(raw_path, route) {
            return Some((entry, rel_path));
        }
    }
    None
}

/// 按路径段边界剥离 SPA 的 `route` 前缀；非根精确相等时返回空串，由调用方决定 308 补尾斜杠。
pub(super) fn strip_route_prefix<'a>(raw_path: &'a str, route: &str) -> Option<&'a str> {
    if route == "/" {
        return Some(raw_path);
    }
    if raw_path == route {
        return Some("");
    }
    raw_path
        .strip_prefix(route)
        .filter(|rest| rest.starts_with('/'))
}

pub(super) fn is_api_path(raw_path: &str, prefixes: &[String]) -> bool {
    let canonical = kxed_core::canonical_path(raw_path);
    prefixes.iter().any(|prefix| {
        matches_segment_prefix(raw_path, prefix)
            || canonical
                .as_deref()
                .is_some_and(|path| matches_segment_prefix(path, prefix))
    })
}

fn matches_segment_prefix(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// `rel_path` 是 SPA 内部带前导 `/` 的原始 URL 路径；百分号编码不解码，编码过的名字不命中，只会少给长期缓存。
pub(super) fn is_immutable(rel_path: &str, patterns: &[Pattern]) -> bool {
    rel_path
        .strip_prefix('/')
        .filter(|path| !path.is_empty())
        .is_some_and(|path| {
            patterns
                .iter()
                .any(|pattern| pattern.matches_with(path, IMMUTABLE_MATCH))
        })
}

pub(super) fn accepts_html(headers: &HeaderMap) -> bool {
    kxed_core::accepts_html(headers)
}

/// 链接预览与广告审核爬虫常发 `Accept: */*` 或不发 `Accept`；`accept_any` 打开时它们访问页面路径也算导航。
/// 带扩展名的路径仍只认 `text/html`，缺失的 `/x.js` 不会被回成 HTML。
pub(super) fn is_page_navigation(rel_path: &str, headers: &HeaderMap, accept_any: bool) -> bool {
    accepts_html(headers)
        || (accept_any && !last_segment_has_dot(rel_path) && accepts_any_media(headers))
}

fn accepts_any_media(headers: &HeaderMap) -> bool {
    let mut values = headers
        .get_all(ACCEPT)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .peekable();
    if values.peek().is_none() {
        return true;
    }
    values
        .flat_map(|value| value.split(','))
        .filter_map(|item| item.split(';').next())
        .any(|media| media.trim() == "*/*")
}

pub(super) fn should_fallback(
    rel_path: &str,
    headers: &HeaderMap,
    fallback_extensions: &[String],
    accept_any: bool,
) -> bool {
    if !is_page_navigation(rel_path, headers, accept_any) {
        return false;
    }
    if !last_segment_has_dot(rel_path) {
        return true;
    }
    let Some(ext) = last_segment_extension(rel_path) else {
        return false;
    };
    fallback_extensions
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(ext))
}

pub(super) fn last_segment_has_dot(path: &str) -> bool {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .is_some_and(|segment| segment.contains('.'))
}

fn last_segment_extension(path: &str) -> Option<&str> {
    let segment = path.trim_end_matches('/').rsplit('/').next()?;
    let dot = segment.rfind('.')?;
    Some(&segment[dot..])
}

pub(super) fn trailing_slash_redirect(route: &str, query: Option<&str>) -> Response {
    let location = match query {
        Some(q) if !q.is_empty() => format!("{route}/?{q}"),
        _ => format!("{route}/"),
    };
    match HeaderValue::from_str(&location) {
        Ok(value) => {
            let mut response = StatusCode::PERMANENT_REDIRECT.into_response();
            response.headers_mut().insert(LOCATION, value);
            response
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

pub(super) fn rewrite_uri_path(request: Request, target_path: &str) -> Option<Request> {
    let uri = target_path.parse::<Uri>().ok()?;
    let (mut parts, _) = request.into_parts();
    parts.uri = uri;
    Some(Request::from_parts(parts, Body::empty()))
}
