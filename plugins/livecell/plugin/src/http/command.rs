//! POST 与 QUERY 命令路径：准入、本机执行、按 page 归址转发与死 page 的重挂信号。

use super::admit::admit_command;
use super::reply::{decode_error_response, draining_reply, remount_reply};
use super::{
    failure_response, json_bytes, peer_addr, protocol_error_response, rejection_response,
    retry_after, status_with_cookie, Caller, LocalGate,
};
use crate::forward::{gone_response_body, LcMessage, LcOp, LcReply, LivecellForward};
use crate::mesh::{OwnerId, MAX_MESH_PAYLOAD};
use crate::placement::Locality;
use crate::{guard_viewer, runtime_error_response, session_cookie, CommandTasks};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use kxed_core::AppCtx;
use kxed_livecell::{ClientKind, LivecellRuntime, ProtocolError, RuntimeError};
use serde_json::value::RawValue;
use std::sync::Arc;

/// 命令在本机执行所需的 runtime、执行面与 forward 未激活时的本机准入闸。
pub(super) struct Target {
    pub(super) runtime: Arc<LivecellRuntime>,
    pub(super) commands: CommandTasks,
    pub(super) local_gate: Option<Arc<LocalGate>>,
}

impl Target {
    async fn local(&self, ctx: AppCtx, body: Vec<u8>) -> axum::response::Response {
        handle_local(&self.runtime, &self.commands, ctx, body).await
    }
}

pub(super) async fn command(
    target: Target,
    forward: Option<Arc<LivecellForward>>,
    ctx: AppCtx,
    request: Request,
    require_query: bool,
) -> axum::response::Response {
    let runtime = target.runtime.clone();
    let recovery = runtime.recovery_enabled();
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
        return crate::identity_unavailable().into_response();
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
) -> axum::response::Response {
    let message = match runtime.decode_message(&body) {
        Ok(message) => message,
        Err(error) => return protocol_error_response(error),
    };
    let Ok(viewer) = guard_viewer(ctx.request_context(), message.guard.as_deref()) else {
        return crate::identity_unavailable().into_response();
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
        Err(RuntimeError::PageNotFound) if runtime.recovery_enabled() => {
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
            let payload = match raw_message_payload(body, None, None) {
                Ok(payload) => payload,
                Err(response) => return *response,
            };
            deliver_owner(forward, node, LcOp::Message, payload, ctx, &probe).await
        }
    }
}

/// `locale` 只在重挂时携带：只有重挂会在 owner 上 mount 新 page。
pub(crate) fn raw_message_payload(
    body: Vec<u8>,
    session: Option<&str>,
    locale: Option<&kxed_livecell::Locale>,
) -> Result<Vec<u8>, Box<axum::response::Response>> {
    let raw = String::from_utf8(body)
        .map_err(|_| Box::new(protocol_error_response(ProtocolError::InvalidOperations)))?;
    let raw = RawValue::from_string(raw)
        .map_err(|_| Box::new(protocol_error_response(ProtocolError::InvalidOperations)))?;
    serde_json::to_vec(&LcMessage {
        session: session.map(str::to_string),
        body: raw,
        locale: locale.map(ToString::to_string),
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
        return crate::identity_unavailable().into_response();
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
