use crate::web_ssr::admission::{RenderAdmission, busy, timed_out};
use crate::web_ssr::bridge::{
    SsrRequestBridge, SsrResponseCookies, validate_same_origin_redirect, validate_ssr_status,
};
use crate::web_ssr::context::{KxedSsrRequest, assemble_default_context, extract_safe_headers};
use crate::web_ssr::cookie::{
    SsrCookiePolicy, SsrSetCookie, append_set_cookies, apply_cache_and_vary_headers,
    apply_cache_and_vary_headers_with_default,
};
use crate::web_ssr::csp::apply_csp_nonce_header;
use crate::web_ssr::document::{DocumentAssemblyInput, assemble_document};
use crate::web_ssr::error::WebSsrError;
use crate::web_ssr::hook::{SsrContributor, SsrDocumentHook};
use crate::web_ssr::http_assets::{
    apply_extra_headers, looks_like_static_asset, run_contributors, run_document_hooks,
    sanitize_relative_path, serve_static_file,
};
use crate::web_ssr::http_shell::{build_request_url, extract_csrf_token, serve_index};
use crate::web_ssr::runtime::SsrRuntime;
use kxed_core::http::extract::{Path, Request, State};
use kxed_core::http::header::{ACCEPT, CACHE_CONTROL, LOCATION};
use kxed_core::http::request::Parts;
use kxed_core::http::response::{Html, IntoResponse, Response};
use kxed_core::http::{HeaderValue, Router, StatusCode, get};
use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, AppErr};
use parking_lot::RwLock;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use url::Url;

pub(crate) struct WebSsrState {
    pub web_dir: PathBuf,
    pub index_html: RwLock<String>,
    pub build_id: RwLock<String>,
    pub origin: Url,
    pub runtime: Arc<dyn SsrRuntime>,
    pub admission: RenderAdmission,
    pub budget: Duration,
    pub max_calls: usize,
    pub api_version: AtomicU32,
    pub cookie_policy: SsrCookiePolicy,
    pub extra_auth_cookies: Vec<String>,
    pub unrendered_routes: Vec<String>,
    pub contributors: Vec<Arc<dyn SsrContributor>>,
    pub document_hooks: Vec<Arc<dyn SsrDocumentHook>>,
    pub dev_vite_client: Option<String>,
    pub csp_nonce_template: Option<String>,
    pub anonymous_cache_control: Option<HeaderValue>,
}

impl WebSsrState {
    pub fn should_render_path(&self, path: &str) -> bool {
        !self.unrendered_routes.iter().any(|route| {
            path.strip_prefix(route.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    }
}

pub(crate) fn router(state: Arc<WebSsrState>, mount_path: &str) -> Router {
    let mount = mount_path.trim_end_matches('/');
    let root_path = if mount.is_empty() {
        "/".to_owned()
    } else {
        mount.to_owned()
    };
    let wildcard_path = format!("{mount}/{{*path}}");

    Router::new()
        .route(&root_path, get(serve_root))
        .route(&wildcard_path, get(serve_wildcard))
        .with_state(state)
}

async fn serve_root(
    State(state): State<Arc<WebSsrState>>,
    request: Request,
) -> Result<Response, AppErr> {
    let (parts, _body) = request.into_parts();
    if state.should_render_path("/") {
        return respond_ssr_or_shell(&state, parts).await;
    }
    serve_index(&state, &parts).await
}

async fn serve_wildcard(
    State(state): State<Arc<WebSsrState>>,
    Path(path): Path<String>,
    request: Request,
) -> Result<Response, AppErr> {
    let safe = sanitize_relative_path(&path)?;
    if looks_like_static_asset(&safe) {
        return serve_static_file(&state.web_dir, &safe, request.headers()).await;
    }
    if safe != std::path::Path::new("index.html")
        && tokio::fs::metadata(state.web_dir.join(&safe))
            .await
            .is_ok_and(|meta| meta.is_file())
    {
        return serve_static_file(&state.web_dir, &safe, request.headers()).await;
    }
    let (parts, _body) = request.into_parts();
    if !state.should_render_path(parts.uri.path()) {
        return serve_index(&state, &parts).await;
    }
    respond_ssr_or_shell(&state, parts).await
}

/// 浏览器导航渲染失败时退回未渲染的 `index.html`：状态码保留 5xx，页面交给客户端渲染，
/// 用户不会看到 JSON 错误信封；非导航请求（`fetch`、探活）照旧拿到错误信封。
async fn respond_ssr_or_shell(state: &WebSsrState, parts: Parts) -> Result<Response, AppErr> {
    let navigation = parts
        .headers
        .get(ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|accept| accept.contains("text/html"));
    let path = parts.uri.path().to_owned();
    let started = std::time::Instant::now();
    match respond_ssr(state, &parts).await {
        Err(err) if navigation && err.status().is_server_error() => {
            crate::web_ssr::trace::record_fallback_shell(&path, err.status().as_u16(), started);
            tracing::warn!(target: "kxed::web_ssr", status = err.status().as_u16(), error = %err, path, "SSR failed, serving the client-rendered shell");
            let mut resp = serve_index(state, &parts).await?;
            *resp.status_mut() = err.status();
            resp.headers_mut()
                .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
            Ok(resp)
        }
        other => other,
    }
}

pub(crate) async fn respond_ssr(state: &WebSsrState, parts: &Parts) -> Result<Response, AppErr> {
    let started = std::time::Instant::now();
    let deadline = tokio::time::Instant::now() + state.budget;
    let _permit = state.admission.admit(deadline).await?;
    let method = parts.method.as_str().to_owned();
    let (request_origin, url_str) = build_request_url(parts, &state.origin);

    let app_ctx = AppCtx::from_extensions(&parts.extensions)
        .unwrap_or_else(|_| AppCtx::new(AppState::default()));
    if let Some(rc) = app_ctx.request_context() {
        rc.attach(Arc::new(SsrResponseCookies::default()));
    }

    let exposed_cookies = state
        .cookie_policy
        .extract(&parts.headers, &state.extra_auth_cookies);
    let has_exposed_cookies = !exposed_cookies.is_empty();
    let safe_headers = extract_safe_headers(&parts.headers);
    let raw_headers = parts.headers.clone();

    let csrf_token = extract_csrf_token(&parts.extensions).await;

    let build_id = state.build_id.read().clone();
    let mut ssr_ctx = assemble_default_context(
        &app_ctx,
        &raw_headers,
        Some(parts.uri.path()),
        parts.uri.query(),
        &exposed_cookies,
        csrf_token,
        &build_id,
        state.api_version.load(Ordering::Acquire),
    )
    .await
    .map_err(AppErr::internal)?;

    let (hydrated_namespaces, contrib_headers, contrib_cookies) = tokio::time::timeout_at(
        deadline,
        run_contributors(
            &state.contributors,
            &app_ctx,
            &url_str,
            &method,
            &raw_headers,
            &exposed_cookies,
            &mut ssr_ctx,
        ),
    )
    .await
    .map_err(|_| timed_out())??;

    let (hook_html, hook_attrs) = tokio::time::timeout_at(
        deadline,
        run_document_hooks(
            &state.document_hooks,
            &app_ctx,
            &url_str,
            &exposed_cookies,
            &ssr_ctx,
        ),
    )
    .await
    .map_err(|_| timed_out())??;

    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
    if remaining.is_zero() {
        return Err(timed_out());
    }

    let bridge = SsrRequestBridge::new(
        app_ctx.clone(),
        tokio::runtime::Handle::current(),
        request_origin.clone(),
        ssr_ctx.trace_id.clone(),
        ssr_ctx.api_version,
        state.max_calls,
    );
    let hydrate_ctx = ssr_ctx.to_dehydrated(&hydrated_namespaces);
    let csp_nonce = ssr_ctx.server_only.csp_nonce.clone();
    let ssr_req = KxedSsrRequest {
        url: url_str,
        method,
        headers: safe_headers,
        cookies: exposed_cookies,
        context: ssr_ctx,
    };

    let result = state
        .runtime
        .render(ssr_req, bridge.clone(), remaining)
        .await
        .map_err(map_ssr_error)?;

    let response_meta = bridge.take_response_meta();
    let procedure_cookies = bridge.take_procedure_cookies();
    let dehydrated_calls = bridge.take_dehydrated_calls();
    let mut all_cookies: Vec<SsrSetCookie> = Vec::new();
    if let Some(c) = &result.set_cookies {
        all_cookies.extend(c.iter().cloned());
    }
    all_cookies.extend(response_meta.set_cookies);
    all_cookies.extend(contrib_cookies);
    all_cookies.extend(procedure_cookies);

    let force_private = hydrate_ctx.viewer.authenticated
        || bridge.requires_private_no_store()
        || !all_cookies.is_empty();

    let redirect_target = match response_meta.redirect.or_else(|| result.redirect.clone()) {
        Some(target) => Some(
            validate_same_origin_redirect(&target, &request_origin).map_err(AppErr::internal)?,
        ),
        None => None,
    };

    if let Some(location) = redirect_target {
        let mut resp = StatusCode::FOUND.into_response();
        let loc_val =
            HeaderValue::from_str(&location).map_err(|e| AppErr::internal(e.to_string()))?;
        resp.headers_mut().insert(LOCATION, loc_val);
        apply_extra_headers(
            resp.headers_mut(),
            &contrib_headers,
            &result,
            &response_meta.headers,
        )?;
        append_set_cookies(resp.headers_mut(), &all_cookies);
        apply_cache_and_vary_headers(resp.headers_mut(), has_exposed_cookies, true);
        return Ok(resp);
    }

    let status_u16 = response_meta.status.or(result.status).unwrap_or(200);
    validate_ssr_status(status_u16, false).map_err(AppErr::internal)?;
    let status = StatusCode::from_u16(status_u16).map_err(|e| AppErr::internal(e.to_string()))?;

    let template = state.index_html.read().clone();
    let html = assemble_document(&DocumentAssemblyInput {
        template_html: &template,
        result: &result,
        response_head: response_meta.head.as_deref(),
        response_html_attrs: &response_meta.html_attrs,
        hook_html: &hook_html,
        hook_html_attrs: &hook_attrs,
        hydrate_ctx: &hydrate_ctx,
        dehydrated_calls: &dehydrated_calls,
        csp_nonce: csp_nonce.as_deref(),
        dev_vite_client: state.dev_vite_client.as_deref(),
    });

    let html_bytes = html.len();
    crate::web_ssr::trace::record_render(
        parts.uri.path(),
        status_u16,
        html_bytes,
        dehydrated_calls.len(),
        csp_nonce.is_some(),
        started,
    );
    let mut resp = (status, Html(html)).into_response();
    apply_extra_headers(
        resp.headers_mut(),
        &contrib_headers,
        &result,
        &response_meta.headers,
    )?;
    let emitted_cookies = append_set_cookies(resp.headers_mut(), &all_cookies);
    apply_cache_and_vary_headers_with_default(
        resp.headers_mut(),
        has_exposed_cookies,
        force_private || emitted_cookies,
        state.anonymous_cache_control.as_ref(),
    );
    apply_csp_nonce_header(
        resp.headers_mut(),
        state.csp_nonce_template.as_deref(),
        csp_nonce.as_deref(),
    );
    Ok(resp)
}

fn map_ssr_error(err: WebSsrError) -> AppErr {
    match err {
        WebSsrError::Timeout => timed_out(),
        WebSsrError::Busy => busy(),
        other => AppErr::internal(other.to_string()),
    }
}
