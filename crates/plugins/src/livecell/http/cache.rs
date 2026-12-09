use super::page::Ingress;
use crate::livecell::error_response::FirstScreen;
use axum::response::Response;
use kxed_livecell::Layout;
use std::time::Duration;

#[cfg(feature = "cache")]
use axum::http::header::{
    AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, COOKIE, ETAG, HOST, IF_NONE_MATCH, VARY,
};
#[cfg(feature = "cache")]
use axum::http::{HeaderMap, HeaderValue, StatusCode};
#[cfg(feature = "cache")]
use axum::response::IntoResponse;
#[cfg(feature = "cache")]
use kxed_livecell::MountError;
#[cfg(feature = "cache")]
use serde::{Deserialize, Serialize};

#[cfg(feature = "cache")]
#[derive(Serialize, Deserialize)]
struct CachedPage {
    status: u16,
    html: String,
    etag: String,
}

/// 匿名可缓存页在 `CachePlugin` 可用时先查服务端 HTML 缓存，命中时不进入准入闸也不挂载 LivecellRuntime。
pub(super) async fn try_hit(
    ingress: &Ingress,
    path: &str,
    query: Option<&str>,
    screen: &FirstScreen<'_>,
    max_age: Duration,
) -> Option<Response> {
    #[cfg(feature = "cache")]
    {
        let cache = ingress.page_cache.as_deref()?;
        let target = cache_target(screen, path, query, max_age)?;
        let stored = match cache.get(&target.key).await {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return None,
            Err(error) => {
                tracing::warn!(%error, "livecell: page cache read failed, rendering from runtime");
                return None;
            }
        };
        let page: CachedPage = serde_json::from_slice(&stored).ok()?;
        Some(cached_response(
            page.status,
            page.html,
            &page.etag,
            max_age,
            screen.headers,
        ))
    }
    #[cfg(not(feature = "cache"))]
    {
        let _ = (ingress, path, query, screen, max_age);
        None
    }
}

/// 服务端缓存未命中时渲染首屏：满足匿名无态条件且 `CachePlugin` 可用时写入服务端缓存，否则回落到原有 `cacheable::render`。
pub(super) async fn render_and_store(
    ingress: &Ingress,
    layout: &Layout,
    path: &str,
    query: Option<&str>,
    screen: &FirstScreen<'_>,
    max_age: Duration,
) -> Option<Response> {
    #[cfg(feature = "cache")]
    if let Some(cache) = ingress.page_cache.as_deref() {
        if let Some(target) = cache_target(screen, path, query, max_age) {
            let runtime = screen.runtime;
            let mounted = match runtime
                .mount_cacheable(path, query, screen.viewer.guard(), target.locale)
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
            let status = mounted.chrome.status_or_ok();
            let etag = format!(
                "\"{:016x}-{:x}\"",
                kxed_livecell::content_hash(&html),
                html.len()
            );
            if status == StatusCode::OK.as_u16() {
                let entry = CachedPage {
                    status,
                    html: html.clone(),
                    etag: etag.clone(),
                };
                if let Ok(payload) = serde_json::to_vec(&entry) {
                    if let Err(error) = cache.insert_with_ttl(target.key, payload, max_age).await {
                        tracing::warn!(%error, "livecell: page cache write skipped");
                    }
                }
            }
            return Some(cached_response(
                status,
                html,
                &etag,
                max_age,
                screen.headers,
            ));
        }
    }
    let _ = ingress;
    super::cacheable::render(layout, path, query, screen, max_age).await
}

#[cfg(feature = "cache")]
struct CacheTarget {
    key: String,
    locale: kxed_livecell::Locale,
}

#[cfg(feature = "cache")]
fn cache_target(
    screen: &FirstScreen<'_>,
    path: &str,
    query: Option<&str>,
    max_age: Duration,
) -> Option<CacheTarget> {
    if max_age.is_zero()
        || screen.viewer.is_authenticated()
        || screen.headers.contains_key(AUTHORIZATION)
        || has_non_locale_cookie(screen.headers, screen.runtime.locale_cookie_name())
    {
        return None;
    }
    let host = normalized_host(screen.headers)?;
    let locale = crate::livecell::locale::negotiate(screen.runtime, screen.headers);
    let locale_text = locale.to_string();
    let query_text = query.unwrap_or_default();
    let key = format!(
        "kxed:livecell:page:v1:{}:{}:{}:{}:{}:{}:{}:{}",
        host.len(),
        host,
        locale_text.len(),
        locale_text,
        path.len(),
        path,
        query_text.len(),
        query_text,
    );
    (key.len() <= crate::cache::MAX_KEY_BYTES).then_some(CacheTarget { key, locale })
}

#[cfg(feature = "cache")]
fn has_non_locale_cookie(headers: &HeaderMap, locale_cookie: &str) -> bool {
    for value in headers.get_all(COOKIE) {
        let Ok(raw) = value.to_str() else { return true };
        for pair in raw.split(';') {
            let trimmed = pair.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((name, _)) = trimmed.split_once('=') else {
                return true;
            };
            if name.trim() != locale_cookie {
                return true;
            }
        }
    }
    false
}

/// 仅读规范化 `Host` 头，忽略 `X-Forwarded-Host`；多条不同 `Host` 头直接绕过防投毒。
#[cfg(feature = "cache")]
fn normalized_host(headers: &HeaderMap) -> Option<String> {
    let mut resolved: Option<String> = None;
    for value in headers.get_all(HOST) {
        let raw = value.to_str().ok()?.trim();
        if raw.is_empty() || raw.bytes().any(|b| b <= 0x20 || b == 0x7f) {
            return None;
        }
        let host = raw.trim_end_matches('.').to_ascii_lowercase();
        match &resolved {
            Some(prev) if prev != &host => return None,
            None => resolved = Some(host),
            Some(_) => {}
        }
    }
    Some(resolved.unwrap_or_default())
}

#[cfg(feature = "cache")]
fn cached_response(
    status: u16,
    html: String,
    etag: &str,
    max_age: Duration,
    request: &HeaderMap,
) -> Response {
    let mut response = if status == StatusCode::OK.as_u16() && matches_etag(request, etag) {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        let mut page = ([(CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response();
        if let Ok(code) = StatusCode::from_u16(status) {
            *page.status_mut() = code;
        }
        page
    };
    let headers = response.headers_mut();
    headers.insert(
        CACHE_CONTROL,
        HeaderValue::from_str(&format!("public, max-age={}", max_age.as_secs()))
            .expect("numeric max-age is valid"),
    );
    headers.insert(
        ETAG,
        HeaderValue::from_str(etag).expect("hex ETag is valid"),
    );
    headers.insert(VARY, HeaderValue::from_static("Accept-Language, Cookie"));
    response
}

#[cfg(feature = "cache")]
fn matches_etag(request: &HeaderMap, etag: &str) -> bool {
    request
        .get_all(IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|value| {
            value.split(',').map(str::trim).any(|candidate| {
                candidate == "*" || candidate.strip_prefix("W/").unwrap_or(candidate) == etag
            })
        })
}

#[cfg(all(test, feature = "cache"))]
mod tests {
    use super::*;

    #[test]
    fn has_non_locale_cookie_respects_custom_locale_cookie_name() {
        let mut headers = HeaderMap::new();
        headers.insert(COOKIE, HeaderValue::from_static("shop_locale=zh-CN"));

        assert!(!has_non_locale_cookie(&headers, "shop_locale"));
        assert!(has_non_locale_cookie(&headers, "kxed_locale"));

        headers.insert(
            COOKIE,
            HeaderValue::from_static("shop_locale=zh-CN; session_id=abc"),
        );
        assert!(has_non_locale_cookie(&headers, "shop_locale"));
    }
}
