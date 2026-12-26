use crate::web_ssr::admission::timed_out;
use crate::web_ssr::context::assemble_default_context;
use crate::web_ssr::csp::apply_csp_nonce_header;
use crate::web_ssr::document::assemble_shell_document;
use crate::web_ssr::http::WebSsrState;
use crate::web_ssr::http_assets::run_document_hooks;
use kxed_core::http::header::CACHE_CONTROL;
use kxed_core::http::request::Parts;
use kxed_core::http::response::{Html, IntoResponse, Response};
use kxed_core::http::{HeaderValue, StatusCode};
use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, AppErr, RequestOrigin};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use url::Url;

/// 优先从请求提取权威 `RequestOrigin`（复用 `SecurityPlugin` 注入的 `RequestScheme` 与 `TrustedForwardedHost`），
/// 当请求缺少 `Host` 头或非法时回退到配置项 `web_ssr.origin`。
pub(crate) fn resolve_request_origin(parts: &Parts, fallback: &Url) -> Url {
    RequestOrigin::from_parts(parts)
        .ok()
        .and_then(|origin| Url::parse(origin.origin()).ok())
        .unwrap_or_else(|| fallback.clone())
}

/// 组装当前请求的完整绝对 URL（优先采用动态请求源）。
pub(crate) fn build_request_url(parts: &Parts, fallback_origin: &Url) -> (Url, String) {
    let origin = resolve_request_origin(parts, fallback_origin);
    let mut full_url = origin.clone();
    full_url.set_path(parts.uri.path());
    full_url.set_query(parts.uri.query());
    let url_str = full_url.to_string();
    (origin, url_str)
}

/// 响应未渲染的客户端壳页（`unrendered_routes` 或 SSR 失败导航降级）：
/// 若注册了标记 `apply_to_unrendered() == true` 的 `SsrDocumentHook` 或启用了自动 CSP nonce 响应头，
/// 则按请求生成独立 `csp_nonce`、执行对应钩子并将 nonce 注入 HTTP `Content-Security-Policy`。
pub(crate) async fn serve_index(state: &WebSsrState, parts: &Parts) -> Result<Response, AppErr> {
    let unrendered_hooks: Vec<Arc<dyn crate::web_ssr::hook::SsrDocumentHook>> = state
        .document_hooks
        .iter()
        .filter(|hook| hook.apply_to_unrendered())
        .cloned()
        .collect();
    if unrendered_hooks.is_empty() && state.csp_nonce_template.is_none() {
        let html = state.index_html.read().clone();
        let mut resp = (StatusCode::OK, Html(html)).into_response();
        resp.headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        return Ok(resp);
    }

    let deadline = tokio::time::Instant::now() + state.budget;
    let (_origin, url_str) = build_request_url(parts, &state.origin);
    let app_ctx = AppCtx::from_extensions(&parts.extensions)
        .unwrap_or_else(|_| AppCtx::new(AppState::default()));
    let exposed_cookies = state
        .cookie_policy
        .extract(&parts.headers, &state.extra_auth_cookies);
    let csrf_token = extract_csrf_token(&parts.extensions).await;
    let build_id = state.build_id.read().clone();
    let ssr_ctx = assemble_default_context(
        &app_ctx,
        &parts.headers,
        Some(parts.uri.path()),
        parts.uri.query(),
        &exposed_cookies,
        csrf_token,
        &build_id,
        state.api_version.load(Ordering::Acquire),
    )
    .await
    .map_err(AppErr::internal)?;

    let csp_nonce = ssr_ctx.server_only.csp_nonce.clone();
    let template = state.index_html.read().clone();
    let html = if unrendered_hooks.is_empty() {
        template
    } else {
        let (hook_html, hook_attrs) = tokio::time::timeout_at(
            deadline,
            run_document_hooks(
                &unrendered_hooks,
                &app_ctx,
                &url_str,
                &exposed_cookies,
                &ssr_ctx,
            ),
        )
        .await
        .map_err(|_| timed_out())??;
        assemble_shell_document(&template, &hook_html, &hook_attrs)
    };

    let mut resp = (StatusCode::OK, Html(html)).into_response();
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    apply_csp_nonce_header(
        resp.headers_mut(),
        state.csp_nonce_template.as_deref(),
        csp_nonce.as_deref(),
    );
    Ok(resp)
}

/// 新建令牌会写会话：匿名访客因此被下发会话 Cookie，直出页被迫 `private, no-store`。
/// 所以只有站点要求同步器令牌时才新建，其余情况只读会话里已有的令牌。
#[cfg(feature = "session")]
pub(crate) async fn extract_csrf_token(extensions: &kxed_core::http::Extensions) -> Option<String> {
    let session = crate::session::Session::from_extensions(extensions).ok()?;
    let mint = kxed_web_site::SitePolicy::from_extensions(extensions)
        .is_some_and(|p| p.security.csrf == kxed_web_site::SiteCsrfPolicy::SynchronizerToken);
    if mint {
        return crate::session::csrf_token(&session).await.ok();
    }
    session
        .get::<String>(crate::session::CSRF_SESSION_KEY)
        .await
        .ok()
        .flatten()
}

#[cfg(not(feature = "session"))]
pub(crate) async fn extract_csrf_token(
    _extensions: &kxed_core::http::Extensions,
) -> Option<String> {
    None
}
