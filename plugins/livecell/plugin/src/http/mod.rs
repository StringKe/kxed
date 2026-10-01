use super::assets;
use super::forward::{gone_response_body, LcMessage, LcOp, LcReply, LivecellForward};
use super::placement::Locality;
use super::{guard_viewer, runtime_error_response, session_cookie, CommandTasks};
use crate::mesh::{OwnerId, MAX_MESH_PAYLOAD};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::Router;
use kxed_core::plugin::PluginTasks;
use kxed_core::AppCtx;
use kxed_livecell::{ClientKind, Layout, LivecellRuntime, ProtocolError, RuntimeError};
use serde_json::value::RawValue;
use std::sync::Arc;

mod admit;
mod page;
mod reply;
mod upload;

use admit::admit_command;
pub(super) use admit::{admit, peer_addr, rejection_response, Caller, LocalGate};
use reply::{decode_error_response, draining_reply, remount_reply};
pub(super) use reply::{
    failure_response, json_bytes, protocol_error_response, retry_after, status_with_cookie,
};

pub(super) fn router(
    endpoint: &str,
    runtime: Arc<LivecellRuntime>,
    layout: Layout,
    forward: Option<Arc<LivecellForward>>,
    local_gate: Option<Arc<LocalGate>>,
    recovery: bool,
    tasks: PluginTasks,
) -> Router {
    let post_runtime = runtime.clone();
    let query_runtime = runtime.clone();
    let upload_runtime = runtime.clone();
    let post_forward = forward.clone();
    let query_forward = forward.clone();
    let upload_forward = forward.clone();
    let post_commands = CommandTasks::installed(tasks.clone());
    let query_commands = post_commands.clone();
    let post_gate = local_gate.clone();
    let methods = post(move |ctx: AppCtx, request: Request| {
        let target = Target {
            runtime: post_runtime.clone(),
            commands: post_commands.clone(),
            local_gate: post_gate.clone(),
            recovery,
        };
        let forward = post_forward.clone();
        async move { command(target, forward, ctx, request, false).await }
    })
    .fallback(move |ctx: AppCtx, request: Request| {
        let target = Target {
            runtime: query_runtime.clone(),
            commands: query_commands.clone(),
            local_gate: None,
            recovery,
        };
        let forward = query_forward.clone();
        async move {
            if request.method().as_str() != "QUERY" {
                return StatusCode::METHOD_NOT_ALLOWED.into_response();
            }
            command(target, forward, ctx, request, true).await
        }
    });
    let mut router = Router::new().route(endpoint, methods);
    let upload_tasks = upload::UploadTasks::new(tasks, runtime.config().max_inflight_uploads);
    router = router.route(
        &format!("{endpoint}/upload"),
        post(move |ctx: AppCtx, request: Request| {
            let runtime = upload_runtime.clone();
            let forward = upload_forward.clone();
            let tasks = upload_tasks.clone();
            async move { upload::upload(runtime.as_ref(), forward, &tasks, ctx, request).await }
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
            local_gate.clone(),
        );
    }
    router
}

/// 命令在本机执行所需的 runtime、执行面、forward 关闭时的本机准入闸与 recovery 开关。
struct Target {
    runtime: Arc<LivecellRuntime>,
    commands: CommandTasks,
    local_gate: Option<Arc<LocalGate>>,
    recovery: bool,
}

impl Target {
    async fn local(&self, ctx: AppCtx, body: Vec<u8>) -> axum::response::Response {
        handle_local(&self.runtime, &self.commands, ctx, body, self.recovery).await
    }
}

async fn command(
    target: Target,
    forward: Option<Arc<LivecellForward>>,
    ctx: AppCtx,
    request: Request,
    require_query: bool,
) -> axum::response::Response {
    let runtime = target.runtime.clone();
    let recovery = target.recovery;
    let headers = request.headers().clone();
    let peer = peer_addr(request.extensions());
    // 准入先于读 body 与解析：来源与并发额度不依赖消息内容，被拒的请求不该再付读取与解析的代价。
    // 此时还没有消息里的 guard，来源取请求的 primary 身份。
    let viewer = guard_viewer(ctx.request_context(), None).unwrap_or_default();
    let caller = Caller {
        headers: &headers,
        viewer: &viewer,
        peer,
    };
    let local_gate = (recovery && !require_query)
        .then_some(target.local_gate.as_deref())
        .flatten();
    let _admission = match admit_command(forward.as_ref(), local_gate, caller).await {
        Ok(admission) => admission,
        Err(rejected) => return rejection_response(&rejected),
    };
    let limit = runtime.config().max_request_bytes;
    let body = match axum::body::to_bytes(request.into_body(), limit).await {
        Ok(body) => Vec::from(body),
        Err(_) => return protocol_error_response(ProtocolError::MessageTooLarge { limit }),
    };
    let Some(forward) = forward else {
        if require_query && !query_probe(&body) {
            return decode_error_response(runtime.as_ref(), &body);
        }
        // forward 关闭时归址不存在，但 recovery 仍会把死 page 翻成 Remount 信号：
        // Remount POST 必须走真正的重挂，否则浏览器只会收到又一条同样的信号。
        if recovery && !require_query && local_remount_probe(&body) {
            let commands = &target.commands;
            return session_cookie::local_remount_command(runtime, commands, ctx, body, &headers)
                .await;
        }
        return target.local(ctx, body).await;
    };
    let Ok(probe) = serde_json::from_slice::<MessageProbe>(&body) else {
        return decode_error_response(runtime.as_ref(), &body);
    };
    if require_query && probe.kind != ClientKind::Query {
        return decode_error_response(runtime.as_ref(), &body);
    }
    let Ok(viewer) = guard_viewer(ctx.request_context(), probe.guard.as_deref()) else {
        return super::identity_unavailable().into_response();
    };
    if probe.kind == ClientKind::Remount {
        let commands = &target.commands;
        return session_cookie::remount_command(
            runtime, commands, forward, ctx, body, &headers, &viewer,
        )
        .await;
    }
    message_command(&target, forward, ctx, probe, body).await
}

async fn handle_local(
    runtime: &LivecellRuntime,
    commands: &CommandTasks,
    ctx: AppCtx,
    body: Vec<u8>,
    recovery: bool,
) -> axum::response::Response {
    let message = match runtime.decode_message(&body) {
        Ok(message) => message,
        Err(error) => return protocol_error_response(error),
    };
    let Ok(viewer) = guard_viewer(ctx.request_context(), message.guard.as_deref()) else {
        return super::identity_unavailable().into_response();
    };
    let dead_page = (
        message.page.clone(),
        message.revision,
        message.event_id.clone(),
    );
    match crate::handle_detached(runtime, commands, message, &viewer).await {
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
    target: &Target,
    forward: Arc<LivecellForward>,
    ctx: AppCtx,
    probe: MessageProbe,
    body: Vec<u8>,
) -> axum::response::Response {
    match forward.locate(&probe.page) {
        Locality::Local => target.local(ctx, body).await,
        Locality::Gone => {
            // Gone 时 owner 侧 handler 尚未运行，只有 recovery 开启才能转成重挂。
            if forward.recovery_enabled() {
                return remount_reply(
                    StatusCode::OK,
                    gone_response_body(&probe.page, probe.revision, Some(&probe.event_id)),
                );
            }
            target.local(ctx, body).await
        }
        Locality::Unsettled => retry_after(StatusCode::SERVICE_UNAVAILABLE),
        Locality::Foreign(node) => {
            let payload = match raw_message_payload(body, None) {
                Ok(payload) => payload,
                Err(response) => return *response,
            };
            deliver_owner(forward, node, LcOp::Message, payload, ctx, &probe).await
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
    serde_json::to_vec(&LcMessage {
        session: session.map(str::to_string),
        body: raw,
    })
    .map_err(|_| Box::new(protocol_error_response(ProtocolError::InvalidOperations)))
}

async fn deliver_owner(
    forward: Arc<LivecellForward>,
    node: OwnerId,
    op: LcOp,
    payload: Vec<u8>,
    ctx: AppCtx,
    probe: &MessageProbe,
) -> axum::response::Response {
    // 转发命令体受 mesh 单帧上限约束：超限只会在传输层退化成一次 503，
    // 直接给出与本地一致的 413 才能让浏览器停止重试。
    if payload.len() > MAX_MESH_PAYLOAD {
        return protocol_error_response(ProtocolError::MessageTooLarge {
            limit: MAX_MESH_PAYLOAD,
        });
    }
    let Ok(viewer) = guard_viewer(ctx.request_context(), probe.guard.as_deref()) else {
        return super::identity_unavailable().into_response();
    };
    let reply = forward.ask_owner(node, op, &viewer, payload.into()).await;
    if let Ok((reply, _)) = &reply {
        forward.record_reply(op, reply);
    }
    match reply {
        Ok((
            LcReply::Inline {
                http_status,
                session,
            },
            body,
        )) => status_with_cookie(http_status, body, session.as_deref()),
        Ok((reply @ LcReply::Stream { .. }, _)) => {
            match forward.fetch_stream(node, &reply, &viewer).await {
                Ok((http_status, session, body)) => {
                    forward.record_ok(op);
                    status_with_cookie(http_status, body, session.as_deref())
                }
                Err(failure) => {
                    let failure = failure.after_reply(probe.kind != ClientKind::Query);
                    failure_response(&forward, op, &failure)
                }
            }
        }
        Ok((LcReply::Missing, _)) => {
            if forward.recovery_enabled() {
                return remount_reply(
                    StatusCode::OK,
                    gone_response_body(&probe.page, probe.revision, Some(&probe.event_id)),
                );
            }
            runtime_error_response(RuntimeError::PageNotFound)
        }
        Ok((LcReply::Draining, _)) => draining_reply(&forward, probe),
        Ok((LcReply::Busy, _)) => retry_after(StatusCode::SERVICE_UNAVAILABLE),
        Err(failure) if failure.owner_stopped() => {
            forward.record_failure(op, &failure);
            draining_reply(&forward, probe)
        }
        Err(failure) => failure_response(&forward, op, &failure),
    }
}

fn local_remount_probe(body: &[u8]) -> bool {
    serde_json::from_slice::<MessageProbe>(body)
        .is_ok_and(|probe| probe.kind == ClientKind::Remount)
}

fn query_probe(body: &[u8]) -> bool {
    serde_json::from_slice::<MessageProbe>(body).is_ok_and(|probe| probe.kind == ClientKind::Query)
}

#[derive(serde::Deserialize)]
pub(super) struct MessageProbe {
    pub page: String,
    #[serde(default)]
    pub guard: Option<String>,
    pub kind: ClientKind,
    pub revision: u64,
    /// 合成的 Remount 信号必须回显它：浏览器靠 event_id 让在途命令失败，
    /// 否则 remount 命令永远发不出去。
    #[serde(default)]
    pub event_id: String,
}
