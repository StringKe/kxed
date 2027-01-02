//! Livecell 服务端 SSE 推送端点（`GET {endpoint}/stream` 与同节点热重绑 `POST {endpoint}/stream/rebind`）及通用 `SseWriter` / `sse_response` 辅助。

mod access;
mod local;
mod proxy;
mod rebind;
#[cfg(test)]
mod tests;
mod writer;

pub use writer::{
    DEFAULT_HEARTBEAT_INTERVAL, SseWriteError, SseWriter, sse_response, sse_response_with_heartbeat,
};

use crate::livecell::forward::gone_response_body;
use crate::livecell::http::{peer_addr, proxied_client};
use crate::livecell::placement::Locality;
use crate::livecell::socket::ForwardSlot;
use crate::livecell::{as_checked_viewer, ctx_viewer, identity_unavailable, with_turn_auth_caches};
use access::{SseAccess, identity_for};
use kxed_core::http::Router;
use kxed_core::http::extract::Json;
use kxed_core::http::extract::Request;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::router::{get, post};
use kxed_core::http::{Extensions, HeaderMap, HeaderName, HeaderValue, StatusCode};
use kxed_core::{AppCtx, Identity};
use kxed_livecell::{ClientKind, ClientMessage, LivecellRuntime, PROTOCOL_VERSION, Viewer};
use local::{LocalStreamArgs, run_local};
use proxy::{ProxyStreamArgs, run_proxy};
use rebind::{SseStreams, handle_rebind};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use writer::sse_response_with_drain;

pub(crate) const HEADER_PAGE: &str = "x-livecell-page";
pub(crate) const HEADER_CONNECTION: &str = "x-livecell-connection";
pub(crate) const HEADER_CSRF: &str = "x-livecell-csrf";
pub(crate) const HEADER_REVISION: &str = "x-livecell-revision";
pub(crate) const HEADER_GUARD: &str = "x-livecell-guard";
pub(crate) const HEADER_EVENT_ID: &str = "x-livecell-event-id";
pub(crate) const HEADER_STREAM_ID: &str = "x-livecell-stream-id";
pub(crate) const HEADER_LAST_EVENT_ID: &str = "last-event-id";
pub(crate) const HEADER_PROBE: &str = "x-livecell-probe";

const HEADER_STREAM_ID_NAME: HeaderName = HeaderName::from_static(HEADER_STREAM_ID);

/// 挂载 `GET {endpoint}/stream` 与 `POST {endpoint}/stream/rebind`。
pub(crate) fn routes(
    router: Router,
    endpoint: &str,
    runtime: Arc<LivecellRuntime>,
    forward_slot: Arc<ForwardSlot>,
) -> Router {
    routes_with_heartbeat(
        router,
        endpoint,
        runtime,
        forward_slot,
        DEFAULT_HEARTBEAT_INTERVAL,
    )
}

pub(crate) fn routes_with_heartbeat(
    router: Router,
    endpoint: &str,
    runtime: Arc<LivecellRuntime>,
    forward_slot: Arc<ForwardSlot>,
    heartbeat: Duration,
) -> Router {
    let streams = SseStreams::default();
    let stream_runtime = runtime.clone();
    let stream_slot = forward_slot.clone();
    let stream_registry = streams.clone();
    router
        .route(
            &format!("{endpoint}/stream"),
            get(move |ctx: AppCtx, request: Request| {
                let runtime = stream_runtime.clone();
                let slot = stream_slot.clone();
                let registry = stream_registry.clone();
                async move { handle_stream(runtime, slot, registry, heartbeat, ctx, request).await }
            }),
        )
        .route(
            &format!("{endpoint}/stream/rebind"),
            post(move |ctx: AppCtx, request: Request| {
                let runtime = runtime.clone();
                let slot = forward_slot.clone();
                let registry = streams.clone();
                async move { handle_rebind(runtime, slot, registry, ctx, request).await }
            }),
        )
}

async fn handle_stream(
    runtime: Arc<LivecellRuntime>,
    forward_slot: Arc<ForwardSlot>,
    streams: SseStreams,
    heartbeat: Duration,
    ctx: AppCtx,
    request: Request,
) -> Response {
    let drain = ctx.app_state().get::<kxed_core::HttpDrainSignal>();
    let headers = request.headers().clone();
    if header_value(&headers, HEADER_PROBE) == Some("1") {
        return sse_response_with_drain(heartbeat, &[], drain, |writer| async move {
            let _ = writer.send_comment("ping").await;
        });
    }
    let message = match extract_connect_message(&headers) {
        Ok(message) => message,
        Err(response) => return *response,
    };
    let last_event_id = parse_last_event_id(&headers);
    let (viewer, checked, mut access) = match parse_client_viewer(
        &ctx,
        request.extensions(),
        &runtime,
        message.guard.as_deref(),
    )
    .await
    {
        Ok(resolved) => resolved,
        Err(response) => return *response,
    };
    if let Err(error) = with_turn_auth_caches(access.refresh()).await {
        return (
            error.status(),
            Json(json!({ "error": "unauthorized", "message": error.to_string() })),
        )
            .into_response();
    }
    let (registration, rebind_rx) = streams.register();
    let stream_id = HeaderValue::from_str(registration.id())
        .expect("stream id contains only ASCII hex characters");
    let extra = [(HEADER_STREAM_ID_NAME, stream_id)];
    sse_response_with_drain(heartbeat, &extra, drain, move |writer| async move {
        let scoped = runtime.clone();
        let scope_viewer = viewer.clone();
        as_checked_viewer(&scoped, &scope_viewer, checked.as_deref(), async move {
            let Some(forward) = forward_slot.get() else {
                Box::pin(run_local(LocalStreamArgs {
                    writer,
                    runtime,
                    forward_slot,
                    viewer,
                    access,
                    message,
                    last_event_id,
                    rebind_rx,
                    _registration: registration,
                }))
                .await;
                return;
            };
            match forward.locate(&message.page) {
                Locality::Foreign(owner) => {
                    run_proxy(ProxyStreamArgs {
                        writer,
                        forward,
                        owner,
                        viewer,
                        access,
                        message,
                        rebind_rx,
                        _registration: registration,
                    })
                    .await;
                }
                Locality::Gone if forward.is_recovery_enabled() => {
                    let body = gone_response_body(
                        &message.page,
                        message.revision,
                        Some(&message.event_id),
                    );
                    let _ = writer.send_data(String::from_utf8_lossy(&body)).await;
                }
                Locality::Unsettled => {}
                _ => {
                    Box::pin(run_local(LocalStreamArgs {
                        writer,
                        runtime,
                        forward_slot,
                        viewer,
                        access,
                        message,
                        last_event_id,
                        rebind_rx,
                        _registration: registration,
                    }))
                    .await;
                }
            }
        })
        .await;
    })
}

pub(crate) fn header_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

pub(crate) fn extract_connect_message(headers: &HeaderMap) -> Result<ClientMessage, Box<Response>> {
    let page = required_header(headers, HEADER_PAGE)?;
    let connection = required_header(headers, HEADER_CONNECTION)?;
    let csrf = required_header(headers, HEADER_CSRF)?;
    let revision = match header_value(headers, HEADER_REVISION) {
        Some(raw) => raw.parse::<u64>().map_err(|_| {
            Box::new(
                (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "invalid_header", "header": HEADER_REVISION })),
                )
                    .into_response(),
            )
        })?,
        None => 0,
    };
    let guard = header_value(headers, HEADER_GUARD).map(str::to_owned);
    let event_id = header_value(headers, HEADER_EVENT_ID)
        .unwrap_or("sse-connect")
        .to_owned();
    Ok(ClientMessage {
        version: PROTOCOL_VERSION,
        kind: ClientKind::Connect,
        page: page.to_owned(),
        connection: connection.to_owned(),
        csrf: csrf.to_owned(),
        event_id,
        revision,
        guard,
        target: "connect".to_owned(),
        payload: serde_json::Value::Null,
        updates: Vec::new(),
        calls: Vec::new(),
        last_applied_seq: None,
    })
}

fn required_header<'a>(headers: &'a HeaderMap, name: &str) -> Result<&'a str, Box<Response>> {
    header_value(headers, name).ok_or_else(|| {
        Box::new(
            (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "missing_header", "header": name })),
            )
                .into_response(),
        )
    })
}

fn parse_last_event_id(headers: &HeaderMap) -> Option<Result<u64, ()>> {
    header_value(headers, HEADER_LAST_EVENT_ID).map(|raw| raw.parse::<u64>().map_err(|_| ()))
}

pub(crate) async fn parse_client_viewer(
    ctx: &AppCtx,
    extensions: &Extensions,
    runtime: &LivecellRuntime,
    guard: Option<&str>,
) -> Result<(Viewer, Option<Arc<Identity>>, SseAccess), Box<Response>> {
    let mut viewer = match ctx_viewer(ctx, guard) {
        Ok(viewer) => viewer,
        Err(_) => return Err(Box::new(identity_unavailable().into_response())),
    };
    if let Some(ip) =
        proxied_client(extensions).or_else(|| peer_addr(extensions).map(|addr| addr.ip()))
    {
        viewer = viewer.with_client_ip(Some(ip));
    }
    let access = SseAccess::new(ctx, &viewer);
    let checked = identity_for(ctx, &viewer);
    let viewer = match crate::livecell::procedures::HostProcedures::app_state_of(runtime) {
        Some(state) => {
            with_turn_auth_caches(crate::livecell::viewer_grants::enrich_viewer(
                &state,
                viewer,
                checked.as_deref(),
            ))
            .await
        }
        None => viewer,
    };
    Ok((viewer, checked, access))
}
