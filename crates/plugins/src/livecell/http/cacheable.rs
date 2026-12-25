use crate::livecell::error_response::FirstScreen;
use kxed_core::http::header::{
    ACCEPT_LANGUAGE, CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH, VARY,
};
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{HeaderMap, HeaderValue, StatusCode};
use kxed_livecell::{Layout, MountError};
use std::time::Duration;

/// 可缓存首屏的响应：`public` 加 `ETag`，不带 `Set-Cookie`，页面不挂 page；`None` 表示路径对应的页面未声明可缓存，调用方回到普通首屏。
/// 语言按 `Accept-Language` 协商，`Vary` 让缓存按语言分别存放。
pub(super) async fn render(
    layout: &Layout,
    path: &str,
    query: Option<&str>,
    screen: &FirstScreen<'_>,
    max_age: Duration,
) -> Option<Response> {
    let runtime = screen.runtime;
    let locale = crate::livecell::locale::negotiate_public(runtime, screen.headers);
    let mounted = match runtime
        .mount_cacheable(path, query, screen.viewer.guard(), locale)
        .await
    {
        Ok(mounted) => mounted,
        Err(MountError::NotCacheable) => return None,
        Err(error) => return Some(screen.mount_failure(error)),
    };
    let html = match layout
        .document(mounted.chrome.title_or(path), &mounted)
        .to_html()
    {
        Ok(html) => html,
        Err(error) => return Some(screen.document_failure(&error)),
    };
    if let Err(error) = runtime.check_document_html(&html) {
        return Some(screen.runtime_failure(error));
    }
    Some(cached(
        mounted.chrome.status_or_ok(),
        html,
        max_age,
        screen.headers,
    ))
}

fn cached(status: u16, html: String, max_age: Duration, request: &HeaderMap) -> Response {
    let etag = format!(
        "\"{:016x}-{:x}\"",
        kxed_livecell::content_hash(&html),
        html.len()
    );
    let mut response = if matches_etag(request, &etag) {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        let mut page = ([(CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response();
        if let Ok(status) = StatusCode::from_u16(status) {
            *page.status_mut() = status;
        }
        page
    };
    let headers = response.headers_mut();
    headers.insert(
        CACHE_CONTROL,
        HeaderValue::from_str(&format!("public, max-age={}", max_age.as_secs()))
            .expect("numeric max-age is a valid header value"),
    );
    headers.insert(
        ETAG,
        HeaderValue::from_str(&etag).expect("hex ETag is a valid header value"),
    );
    headers.insert(VARY, HeaderValue::from_name(ACCEPT_LANGUAGE));
    response
}

fn matches_etag(request: &HeaderMap, etag: &str) -> bool {
    request
        .get(IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value.split(',').map(str::trim).any(|candidate| {
                candidate == "*" || candidate.strip_prefix("W/").unwrap_or(candidate) == etag
            })
        })
}
