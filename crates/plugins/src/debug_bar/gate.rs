//! 请求级门禁中间件 `DebugGateLayer`：非受权请求零采集直通；受权请求绑定 `DebugTraceSession`、
//! 附加 `X-Kxed-Debug-Id` 响应头，对未自行注入的 HTML 响应执行兜底注入并封存到 `DebugStore`。

use crate::debug_bar::access::{DEBUG_HEADER, DebugAccessCheck, evaluate_access};
use crate::debug_bar::config::DebugBarConfig;
use crate::debug_bar::store::{DebugStore, seal_snapshot};
use http_body_util::BodyExt;
use kxed_core::debug_trace::{DebugTraceSession, TraceRegistry, scope};
use kxed_core::http::body::Body;
use kxed_core::http::extract::MatchedPath;
use kxed_core::http::middleware::{BoxHttpService, Middleware};
use kxed_core::http::{HeaderMap, HeaderValue, Request, Response, header};
use kxed_core::request::RequestContext;
use std::sync::Arc;

const MAX_INJECT_HTML_BYTES: usize = 16 * 1024 * 1024;
const ROOT_MARKER: &str = "id=\"kxed-debug-root\"";

#[derive(Clone)]
pub(crate) struct DebugGateState {
    pub(crate) config: Arc<DebugBarConfig>,
    pub(crate) store: Arc<DebugStore>,
    pub(crate) registry: Arc<TraceRegistry>,
    pub(crate) is_dev: bool,
    pub(crate) custom_check: Option<DebugAccessCheck>,
    pub(crate) cookie_key: [u8; 32],
}

#[derive(Clone)]
pub(crate) struct DebugGateLayer {
    state: Arc<DebugGateState>,
}

impl DebugGateLayer {
    pub(crate) fn new(state: Arc<DebugGateState>) -> Self {
        Self { state }
    }
}

impl Middleware for DebugGateLayer {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let state = self.state.clone();
        BoxHttpService::from_fn(move |request: Request| {
            let next = next.clone();
            let state = state.clone();
            async move {
                let path = request.uri().path().to_owned();
                if is_debug_endpoint(&path, &state.config.endpoint) {
                    return next.call(request).await;
                }
                let Some(req_ctx) = request.extensions().get::<RequestContext>().cloned() else {
                    return next.call(request).await;
                };
                let Some(viewer) = evaluate_access(
                    &req_ctx,
                    request.headers(),
                    &state.config,
                    state.is_dev,
                    state.custom_check.as_ref(),
                    &state.cookie_key,
                )
                .await
                else {
                    return next.call(request).await;
                };
                if !viewer.cookie_active {
                    return next.call(request).await;
                }

                let trace_id = uuid::Uuid::new_v4().simple().to_string();
                let route = request
                    .extensions()
                    .get::<MatchedPath>()
                    .map(|m| m.as_str().to_owned())
                    .unwrap_or_else(|| path.clone());
                let method = request.method().as_str().to_owned();
                let locale = crate::debug_bar::i18n::resolve_debug_locale(
                    &req_ctx.app_state(),
                    request.headers(),
                    Some(&path),
                    request.uri().query(),
                    request.extensions(),
                );
                let thresholds = state.config.thresholds(state.is_dev);
                let session = Arc::new(DebugTraceSession::new(
                    trace_id.clone(),
                    viewer.owner_subject,
                    state.config.endpoint.clone(),
                    locale,
                    method,
                    route,
                    req_ctx.request_id().to_owned(),
                    state.config.limits(),
                    thresholds,
                ));
                req_ctx.attach(session.clone());
                record_inbound_cookies_and_guards(request.headers(), &req_ctx, &session);

                let response = scope(session.clone(), next.call(request)).await;
                record_outbound_cookies(response.headers(), &session);
                finalize_response(response, &session, &state).await
            }
        })
    }
}

async fn finalize_response(
    mut response: Response,
    session: &Arc<DebugTraceSession>,
    state: &DebugGateState,
) -> Response {
    let status = response.status().as_u16();
    if let Ok(value) = HeaderValue::from_str(session.trace_id()) {
        response.headers_mut().insert(DEBUG_HEADER, value);
    }

    let is_html = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("text/html"));
    let is_encoded = response.headers().contains_key(header::CONTENT_ENCODING);

    let mut response_bytes = response
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);

    if is_html && !is_encoded {
        let (mut parts, body) = response.into_parts();
        if let Ok(collected) = body.collect().await {
            let raw = collected.to_bytes();
            response_bytes = raw.len();
            session.set_response_meta(status, response_bytes);
            let final_bytes = if raw.len() <= MAX_INJECT_HTML_BYTES {
                inject_html_fallback(raw, session)
            } else {
                raw
            };
            parts.headers.remove(header::CONTENT_LENGTH);
            response = Response::from_parts(parts, Body::from(final_bytes));
        } else {
            session.set_response_meta(status, response_bytes);
            response = Response::from_parts(parts, Body::empty());
        }
    } else {
        session.set_response_meta(status, response_bytes);
    }

    let thresholds = session.thresholds();
    let record = seal_snapshot(session.snapshot(), &state.registry, &thresholds);
    state.store.push(record);
    response
}

fn inject_html_fallback(raw: bytes::Bytes, session: &DebugTraceSession) -> bytes::Bytes {
    let Ok(html) = std::str::from_utf8(&raw) else {
        return raw;
    };
    if html.contains(ROOT_MARKER) {
        return raw;
    }
    let injection = session.injection().to_html(None);
    let Some(pos) = html.to_ascii_lowercase().rfind("</body>") else {
        return raw;
    };
    let mut out = String::with_capacity(html.len() + injection.len());
    out.push_str(&html[..pos]);
    out.push_str(&injection);
    out.push_str(&html[pos..]);
    bytes::Bytes::from(out)
}

fn record_inbound_cookies_and_guards(
    headers: &HeaderMap,
    req_ctx: &RequestContext,
    session: &DebugTraceSession,
) {
    if let Some(raw) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) {
        for (name, len) in kxed_core::debug_trace::redact::redact_cookie_header(raw) {
            session.push_entry(
                kxed_core::debug_trace::TraceEntry::new("session", "cookie.inbound", name.clone())
                    .with_field("op", "cookie.in")
                    .with_field("name", name)
                    .with_field("bytes", len)
                    .with_field("status", "redacted"),
            );
        }
    }
    if let Some(identity) = req_ctx.identity() {
        let summary = match identity.tenant() {
            Some(tenant) => format!("{} (tenant={})", identity.subject(), tenant),
            None => identity.subject().to_owned(),
        };
        session.push_entry(
            kxed_core::debug_trace::TraceEntry::new("session", "auth.guard", summary)
                .with_field("op", "auth.guard")
                .with_field("guard", identity.guard().as_str())
                .with_field("scheme", format!("{:?}", identity.scheme()))
                .with_field("status", "authenticated"),
        );
    }
}

fn record_outbound_cookies(headers: &HeaderMap, session: &DebugTraceSession) {
    for raw in headers.get_all(header::SET_COOKIE) {
        if let Ok(text) = raw.to_str() {
            let clean = kxed_core::debug_trace::redact::redact_set_cookie_header(text);
            let name = clean
                .split_once('=')
                .map_or("cookie", |(n, _)| n)
                .to_owned();
            session.push_entry(
                kxed_core::debug_trace::TraceEntry::new("session", "cookie.outbound", clean)
                    .with_field("op", "cookie.out")
                    .with_field("name", name)
                    .with_field("status", "redacted"),
            );
        }
    }
}

fn is_debug_endpoint(path: &str, endpoint: &str) -> bool {
    path == endpoint
        || path
            .strip_prefix(endpoint)
            .is_some_and(|rest| rest.starts_with('/'))
}
