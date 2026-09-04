use super::assets;
use super::forward::{
    gone_response_body, unavailable_response_body, ForwardFailure, LivewireForward, LwMessage,
    LwOp, LwReply, RETRY_AFTER,
};
use super::placement::Locality;
use super::{runtime_error_response, session_cookie, viewer};
use crate::AppCtx;
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::CONTENT_TYPE;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::Router;
use kxed_livewire::{ClientKind, Layout, LivewireRuntime, ProtocolError, RuntimeError};
use serde_json::value::RawValue;
use std::sync::Arc;

mod admit;
mod page;
mod upload;

pub(super) use admit::{admit, rejection_response};

pub(super) fn router(
    endpoint: &str,
    runtime: Arc<LivewireRuntime>,
    layout: Layout,
    forward: Option<Arc<LivewireForward>>,
    recovery: bool,
) -> Router {
    let post_runtime = runtime.clone();
    let query_runtime = runtime.clone();
    let upload_runtime = runtime.clone();
    let post_forward = forward.clone();
    let query_forward = forward.clone();
    let upload_forward = forward.clone();
    let methods = post(move |ctx: AppCtx, request: Request| {
        let runtime = post_runtime.clone();
        let forward = post_forward.clone();
        async move { command(runtime, forward, recovery, ctx, request, false).await }
    })
    .fallback(move |ctx: AppCtx, request: Request| {
        let runtime = query_runtime.clone();
        let forward = query_forward.clone();
        async move {
            if request.method().as_str() != "QUERY" {
                return StatusCode::METHOD_NOT_ALLOWED.into_response();
            }
            command(runtime, forward, recovery, ctx, request, true).await
        }
    });
    let mut router = Router::new().route(endpoint, methods);
    router = router.route(
        &format!("{endpoint}/upload"),
        post(move |ctx: AppCtx, request: Request| {
            let runtime = upload_runtime.clone();
            let forward = upload_forward.clone();
            async move { upload::upload(runtime.as_ref(), forward, ctx, request).await }
        }),
    );
    router = router.route(&format!("{endpoint}/runtime.js"), get(assets::runtime));
    router = router.route(&format!("{endpoint}/style.css"), get(assets::style));
    let asset_layout = layout.clone();
    let asset_runtime = runtime.clone();
    router = router.route(
        &format!("{endpoint}/assets/{{*asset}}"),
        get(
            move |axum::extract::Path(asset): axum::extract::Path<String>| {
                let layout = asset_layout.clone();
                let runtime = asset_runtime.clone();
                async move { assets::layout(layout, runtime, asset).await }
            },
        ),
    );
    for path in runtime.paths() {
        router = page::page_route(
            router,
            endpoint,
            path,
            runtime.clone(),
            layout.clone(),
            forward.clone(),
        );
    }
    router
}

async fn command(
    runtime: Arc<LivewireRuntime>,
    forward: Option<Arc<LivewireForward>>,
    recovery: bool,
    ctx: AppCtx,
    request: Request,
    require_query: bool,
) -> axum::response::Response {
    let headers = request.headers().clone();
    let limit = runtime.config().max_request_bytes;
    let body = match axum::body::to_bytes(request.into_body(), limit).await {
        Ok(body) => body.to_vec(),
        Err(_) => return protocol_error_response(ProtocolError::MessageTooLarge { limit }),
    };
    let Some(forward) = forward else {
        // forward 关闭时归址不存在，但 recovery 仍会把死 page 翻成 Remount 信号：
        // Remount POST 必须走真正的重挂，否则浏览器只会收到又一条同样的信号。
        if recovery && !require_query && local_remount_probe(&body) {
            return session_cookie::local_remount_command(runtime, ctx, body, &headers).await;
        }
        return handle_local(runtime.as_ref(), ctx, body, recovery).await;
    };
    let Ok(probe) = serde_json::from_slice::<MessageProbe>(&body) else {
        return decode_error_response(runtime.as_ref(), &body);
    };
    if require_query && probe.kind != ClientKind::Query {
        return decode_error_response(runtime.as_ref(), &body);
    }
    let _admission = match admit(&forward, &headers).await {
        Ok(admission) => admission,
        Err(rejected) => return rejection_response(&rejected),
    };
    if probe.kind == ClientKind::Remount {
        return session_cookie::remount_command(runtime, forward, ctx, body, &headers).await;
    }
    message_command(runtime, forward, recovery, ctx, probe, body).await
}

async fn handle_local(
    runtime: &LivewireRuntime,
    ctx: AppCtx,
    body: Vec<u8>,
    recovery: bool,
) -> axum::response::Response {
    let message = match runtime.decode_message(&body) {
        Ok(message) => message,
        Err(error) => return protocol_error_response(error),
    };
    let identity = ctx.identity();
    let dead_page = (
        message.page.clone(),
        message.revision,
        message.event_id.clone(),
    );
    match runtime.handle(message, &viewer(identity.as_deref())).await {
        Ok(response) => match runtime.encode_response(&response) {
            Ok(bytes) => json_bytes(StatusCode::OK, bytes),
            Err(error) => runtime_error_response(error),
        },
        Err(RuntimeError::PageNotFound) if recovery => {
            // recovery 开启时 owner 侧 handler 尚未运行，死 page 转成可重挂信号。
            remount_reply(
                StatusCode::OK,
                gone_response_body(&dead_page.0, dead_page.1, Some(&dead_page.2)),
            )
        }
        Err(error) => runtime_error_response(error),
    }
}

async fn message_command(
    runtime: Arc<LivewireRuntime>,
    forward: Arc<LivewireForward>,
    recovery: bool,
    ctx: AppCtx,
    probe: MessageProbe,
    body: Vec<u8>,
) -> axum::response::Response {
    match forward.locate(&probe.page) {
        Locality::Local => handle_local(runtime.as_ref(), ctx, body, recovery).await,
        Locality::Gone => {
            // Gone 时 owner 侧 handler 尚未运行，只有 recovery 开启才能转成重挂。
            if forward.recovery_enabled() {
                return remount_reply(
                    StatusCode::OK,
                    gone_response_body(&probe.page, probe.revision, Some(&probe.event_id)),
                );
            }
            handle_local(runtime.as_ref(), ctx, body, recovery).await
        }
        Locality::Unsettled => retry_after(StatusCode::SERVICE_UNAVAILABLE),
        Locality::Foreign(node) => {
            let payload = match raw_message_payload(body, None) {
                Ok(payload) => payload,
                Err(response) => return *response,
            };
            deliver_owner(forward, node, LwOp::Message, payload, ctx, &probe).await
        }
    }
}

pub(super) fn raw_message_payload(
    body: Vec<u8>,
    session: Option<&str>,
) -> Result<Vec<u8>, Box<axum::response::Response>> {
    let raw = String::from_utf8(body)
        .map_err(|_| Box::new(protocol_error_response(ProtocolError::InvalidOperations)))?;
    let raw = RawValue::from_string(raw)
        .map_err(|_| Box::new(protocol_error_response(ProtocolError::InvalidOperations)))?;
    serde_json::to_vec(&LwMessage {
        session: session.map(str::to_string),
        body: raw,
    })
    .map_err(|_| Box::new(protocol_error_response(ProtocolError::InvalidOperations)))
}

async fn deliver_owner(
    forward: Arc<LivewireForward>,
    node: kxed_fabric::NodeId,
    op: LwOp,
    payload: Vec<u8>,
    ctx: AppCtx,
    probe: &MessageProbe,
) -> axum::response::Response {
    let identity = ctx.identity();
    let viewer = viewer(identity.as_deref());
    match forward.ask_owner(node, op, &viewer, payload.into()).await {
        Ok((
            LwReply::Inline {
                http_status,
                session,
            },
            body,
        )) => {
            forward.record_ok(op);
            status_with_cookie(http_status, body, session.as_deref())
        }
        Ok((reply @ LwReply::Stream { .. }, _)) => {
            match forward.fetch_stream(node, &reply, &viewer).await {
                Ok((http_status, session, body)) => {
                    forward.record_ok(op);
                    status_with_cookie(http_status, body, session.as_deref())
                }
                Err(failure) => failure_response(&forward, op, &failure),
            }
        }
        Ok((LwReply::Missing, _)) => {
            if forward.recovery_enabled() {
                return remount_reply(
                    StatusCode::OK,
                    gone_response_body(&probe.page, probe.revision, Some(&probe.event_id)),
                );
            }
            runtime_error_response(RuntimeError::PageNotFound)
        }
        Ok((LwReply::Draining, _)) => {
            if forward.recovery_enabled() {
                return remount_reply(
                    StatusCode::OK,
                    unavailable_response_body(&probe.page, probe.revision, Some(&probe.event_id)),
                );
            }
            retry_after(StatusCode::SERVICE_UNAVAILABLE)
        }
        Ok((LwReply::Busy, _)) => retry_after(StatusCode::SERVICE_UNAVAILABLE),
        Err(failure) => failure_response(&forward, op, &failure),
    }
}

fn local_remount_probe(body: &[u8]) -> bool {
    serde_json::from_slice::<MessageProbe>(body)
        .is_ok_and(|probe| probe.kind == ClientKind::Remount)
}

pub(super) fn status_with_cookie(
    http_status: u16,
    body: bytes::Bytes,
    session: Option<&str>,
) -> axum::response::Response {
    let status = StatusCode::from_u16(http_status).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut response = json_bytes(status, body.to_vec());
    if let Some(session) = session {
        session_cookie::apply(&mut response, session);
    }
    response
}

fn remount_reply(status: StatusCode, body: bytes::Bytes) -> axum::response::Response {
    json_bytes(status, body.to_vec())
}

pub(super) fn failure_response(
    forward: &Arc<LivewireForward>,
    op: LwOp,
    failure: &ForwardFailure,
) -> axum::response::Response {
    forward.record_failure(op, failure);
    let status =
        StatusCode::from_u16(failure.http_status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    retry_after(status)
}

pub(super) fn retry_after(status: StatusCode) -> axum::response::Response {
    let mut response = json_bytes(
        status,
        serde_json::to_vec(&serde_json::json!({
            "error": "Livewire forward is temporarily unavailable"
        }))
        .expect("Livewire forward error JSON"),
    );
    response.headers_mut().insert(
        axum::http::header::RETRY_AFTER,
        RETRY_AFTER.parse().expect("retry after"),
    );
    response
}

// 探针失败或 kind 不符时交给 engine 的完整校验，产生与今天逐字节相同的 400 语义。
fn decode_error_response(runtime: &LivewireRuntime, body: &[u8]) -> axum::response::Response {
    match runtime.decode_message(body) {
        Ok(_) => protocol_error_response(ProtocolError::InvalidOperations),
        Err(error) => protocol_error_response(error),
    }
}

pub(super) fn protocol_error_response(error: ProtocolError) -> axum::response::Response {
    let status = match error {
        ProtocolError::MessageTooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
        _ => StatusCode::BAD_REQUEST,
    };
    json_bytes(
        status,
        serde_json::to_vec(&serde_json::json!({ "error": error.to_string() }))
            .expect("Livewire protocol error JSON"),
    )
}

pub(super) fn json_bytes(status: StatusCode, bytes: Vec<u8>) -> axum::response::Response {
    (
        status,
        [(CONTENT_TYPE, "application/json; charset=utf-8")],
        Body::from(bytes),
    )
        .into_response()
}

#[derive(serde::Deserialize)]
pub(super) struct MessageProbe {
    pub page: String,
    pub kind: ClientKind,
    pub revision: u64,
    /// 合成的 Remount 信号必须回显它：浏览器靠 event_id 让在途命令失败，
    /// 否则 remount 命令永远发不出去。
    #[serde(default)]
    pub event_id: String,
}
