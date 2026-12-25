//! 受保护的 `/_debug/*` HTTP 端点：查询本人 trace 列表/详情、清空缓冲、Cookie 激活、三语词典与同源前端资产。

use crate::debug_bar::access::{
    AuthorizedViewer, build_cookie_header, evaluate_access, is_same_origin_mutation,
};
use crate::debug_bar::gate::DebugGateState;
use crate::debug_bar::i18n::{export_dictionary, resolve_debug_locale};
use kxed_core::http::extract::{Path, Query, State};
use kxed_core::http::response::{IntoResponse, Json, Response};
use kxed_core::http::{Extensions, HeaderMap, HeaderValue, Router, StatusCode, get, header, post};
use kxed_core::request::RequestContext;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

const DEBUG_JS: &str = include_str!("../../assets/debug_bar/kxed-debug.js");
const PANELS_JS: &str = include_str!("../../assets/debug_bar/panels.js");
const DEBUG_CSS: &str = include_str!("../../assets/debug_bar/kxed-debug.css");

#[derive(Deserialize)]
struct TracesQuery {
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct I18nQuery {
    locale: Option<String>,
}

pub(crate) fn router(state: Arc<DebugGateState>) -> Router {
    let base = state.config.endpoint.trim_end_matches('/').to_owned();
    Router::new()
        .route(
            &format!("{base}/traces"),
            get(list_traces).delete(clear_traces),
        )
        .route(&format!("{base}/traces/{{id}}"), get(get_trace))
        .route(&format!("{base}/activate"), post(activate_cookie))
        .route(&format!("{base}/deactivate"), post(deactivate_cookie))
        .route(&format!("{base}/i18n"), get(get_i18n))
        .route(&format!("{base}/assets/kxed-debug.js"), get(serve_debug_js))
        .route(&format!("{base}/assets/panels.js"), get(serve_panels_js))
        .route(
            &format!("{base}/assets/kxed-debug.css"),
            get(serve_debug_css),
        )
        .with_state(state)
}

async fn authorize_viewer(
    state: &DebugGateState,
    ctx: &RequestContext,
    headers: &HeaderMap,
) -> Result<AuthorizedViewer, StatusCode> {
    evaluate_access(
        ctx,
        headers,
        &state.config,
        state.is_dev,
        state.custom_check.as_ref(),
        &state.cookie_key,
    )
    .await
    .ok_or(StatusCode::FORBIDDEN)
}

async fn list_traces(
    State(state): State<Arc<DebugGateState>>,
    ctx: RequestContext,
    headers: HeaderMap,
    Query(query): Query<TracesQuery>,
) -> Result<Response, StatusCode> {
    let viewer = authorize_viewer(&state, &ctx, &headers).await?;
    let limit = query.limit.unwrap_or(30).clamp(1, 200);
    let traces = state.store.list_for_owner(&viewer.owner_subject, limit);
    Ok(Json(json!({
        "traces": traces,
        "active": viewer.cookie_active,
    }))
    .into_response())
}

async fn get_trace(
    State(state): State<Arc<DebugGateState>>,
    ctx: RequestContext,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, StatusCode> {
    let viewer = authorize_viewer(&state, &ctx, &headers).await?;
    let Some(record) = state.store.get_for_owner(&viewer.owner_subject, &id) else {
        return Err(StatusCode::NOT_FOUND);
    };
    Ok(Json(record.as_ref()).into_response())
}

async fn clear_traces(
    State(state): State<Arc<DebugGateState>>,
    ctx: RequestContext,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    let viewer = authorize_viewer(&state, &ctx, &headers).await?;
    if !is_same_origin_mutation(&headers) {
        return Err(StatusCode::FORBIDDEN);
    }
    let cleared = state.store.clear_for_owner(&viewer.owner_subject);
    Ok(Json(json!({ "cleared": cleared })).into_response())
}

async fn activate_cookie(
    State(state): State<Arc<DebugGateState>>,
    ctx: RequestContext,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    toggle_cookie(&state, &ctx, &headers, true).await
}

async fn deactivate_cookie(
    State(state): State<Arc<DebugGateState>>,
    ctx: RequestContext,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    toggle_cookie(&state, &ctx, &headers, false).await
}

async fn toggle_cookie(
    state: &DebugGateState,
    ctx: &RequestContext,
    headers: &HeaderMap,
    activate: bool,
) -> Result<Response, StatusCode> {
    let viewer = authorize_viewer(state, ctx, headers).await?;
    if !is_same_origin_mutation(headers) {
        return Err(StatusCode::FORBIDDEN);
    }
    let cookie = build_cookie_header(
        &viewer.owner_subject,
        &state.cookie_key,
        activate,
        !state.is_dev,
    );
    let mut response = Json(json!({ "active": activate })).into_response();
    if let Ok(value) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
    Ok(response)
}

async fn get_i18n(
    State(state): State<Arc<DebugGateState>>,
    ctx: RequestContext,
    headers: HeaderMap,
    extensions: Extensions,
    Query(query): Query<I18nQuery>,
) -> Result<Response, StatusCode> {
    let _viewer = authorize_viewer(&state, &ctx, &headers).await?;
    let locale = match query
        .locale
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        Some(explicit) => explicit.to_owned(),
        None => resolve_debug_locale(&ctx.app_state(), &headers, None, None, &extensions),
    };
    Ok(Json(export_dictionary(&locale)).into_response())
}

async fn serve_debug_js(
    State(state): State<Arc<DebugGateState>>,
    ctx: RequestContext,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    let _viewer = authorize_viewer(&state, &ctx, &headers).await?;
    Ok(static_asset(DEBUG_JS, "text/javascript; charset=utf-8"))
}

async fn serve_panels_js(
    State(state): State<Arc<DebugGateState>>,
    ctx: RequestContext,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    let _viewer = authorize_viewer(&state, &ctx, &headers).await?;
    Ok(static_asset(PANELS_JS, "text/javascript; charset=utf-8"))
}

async fn serve_debug_css(
    State(state): State<Arc<DebugGateState>>,
    ctx: RequestContext,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    let _viewer = authorize_viewer(&state, &ctx, &headers).await?;
    Ok(static_asset(DEBUG_CSS, "text/css; charset=utf-8"))
}

fn static_asset(body: &'static str, content_type: &'static str) -> Response {
    let etag = format!(
        "\"{}\"",
        const_hex::encode(&blake3::hash(body.as_bytes()).as_bytes()[..8])
    );
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    if let Ok(val) = HeaderValue::from_str(&etag) {
        headers.insert(header::ETAG, val);
    }
    response
}
