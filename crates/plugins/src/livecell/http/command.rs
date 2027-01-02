//! POST 与 QUERY 命令路径：准入、本机执行、按 page 归址转发与死 page 的重挂信号。

use super::admit::admit_command;
use super::reply::{decode_error_response, draining_reply, remount_reply};
use super::{
    Caller, LocalGate, failure_response, json_bytes, peer_addr, protocol_error_response,
    proxied_client, rejection_response, retry_after, status_with_cookie,
};
use crate::livecell::forward::{LcMessage, LcOp, LcReply, LivecellForward, gone_response_body};
use crate::livecell::mesh::{MAX_MESH_PAYLOAD, OwnerId};
use crate::livecell::placement::Locality;
use crate::livecell::{CommandTasks, ctx_viewer, runtime_error_response, session_cookie};
use kxed_core::AppCtx;
use kxed_core::http::StatusCode;
use kxed_core::http::extract::Request;
use kxed_core::http::response::IntoResponse;
use kxed_livecell::{ClientKind, DETACHED_PAGE, LivecellRuntime, ProtocolError, RuntimeError};
use serde_json::value::RawValue;
use std::sync::Arc;

/// 命令在本机执行所需的 runtime、执行面与 forward 未激活时的本机准入闸。
pub(super) struct Target {
    pub(super) runtime: Arc<LivecellRuntime>,
    pub(super) commands: CommandTasks,
    pub(super) local_gate: Option<Arc<LocalGate>>,
}

impl Target {
    async fn local(&self, ctx: AppCtx, body: Vec<u8>) -> kxed_core::http::response::Response {
        handle_local(&self.runtime, &self.commands, ctx, body).await
    }
}

pub(super) async fn command(
    target: Target,
    forward: Option<Arc<LivecellForward>>,
    ctx: AppCtx,
    request: Request,
    require_query: bool,
) -> kxed_core::http::response::Response {
    let runtime = target.runtime.clone();
    let recovery = runtime.is_recovery_enabled();
    let (parts, req_body) = request.into_parts();
    let headers = parts.headers;
    let extensions = parts.extensions;
    let supports_region_patch = kxed_livecell::has_region_patch_cap(
        headers
            .get(kxed_livecell::CAPS_HEADER)
            .and_then(|value| value.to_str().ok()),
    );
    kxed_livecell::with_region_patch_cap(
        supports_region_patch,
        Box::pin(async move {
            let peer = peer_addr(&extensions);
            let client = proxied_client(&extensions);
            // 准入先于读 body 与解析：来源与并发额度不依赖消息内容，被拒的请求不该再付读取与解析的代价。
            // 此时还没有消息里的 guard，来源取请求的 primary 身份。
            let viewer = ctx_viewer(&ctx, None).unwrap_or_default();
            let caller = Caller {
                client,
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
            let body = match kxed_core::http::body::to_bytes(req_body, limit).await {
                Ok(body) => Vec::from(body),
                Err(_) => return protocol_error_response(ProtocolError::MessageTooLarge { limit }),
            };
            let Some(forward) = forward else {
                if require_query && !query_probe(&body) {
                    return decode_error_response(runtime.as_ref(), &body);
                }
                // forward 关闭时归址不存在，但 recovery 仍会把失效 page 转成 Remount 信号：Remount POST 必须走重挂路径，否则浏览器只会再次收到 Remount 信号。
                if recovery && !require_query && local_remount_probe(&body) {
                    let commands = &target.commands;
                    return session_cookie::local_remount_command(
                        runtime,
                        commands,
                        ctx,
                        body,
                        &headers,
                        &extensions,
                    )
                    .await;
                }
                // 可缓存首屏的挂载不依赖 recovery，却同样在本机建 page 与 session：recovery 关闭时前面没有过闸，在这里补上。
                if !require_query && attach_probe(&body) {
                    let late = Caller {
                        client,
                        viewer: &viewer,
                        peer,
                    };
                    let _admission = match target.local_gate.as_deref() {
                        Some(gate) => match gate.admit(late).await {
                            Ok(admission) => Some(admission),
                            Err(rejected) => return rejection_response(&rejected),
                        },
                        None => None,
                    };
                    let commands = &target.commands;
                    return session_cookie::local_remount_command(
                        runtime,
                        commands,
                        ctx,
                        body,
                        &headers,
                        &extensions,
                    )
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
            let Ok(viewer) =
                crate::livecell::viewer_grants::ctx_viewer_async(&ctx, probe.guard.as_deref())
                    .await
            else {
                return crate::livecell::identity_unavailable().into_response();
            };
            if probe.kind == ClientKind::Remount {
                let commands = &target.commands;
                return session_cookie::remount_command(
                    runtime,
                    commands,
                    forward,
                    ctx,
                    body,
                    (&headers, &extensions),
                    &viewer,
                )
                .await;
            }
            message_command(&target, forward, ctx, probe, body).await
        }),
    )
    .await
}

async fn handle_local(
    runtime: &LivecellRuntime,
    commands: &CommandTasks,
    ctx: AppCtx,
    body: Vec<u8>,
) -> kxed_core::http::response::Response {
    let message = match runtime.decode_command(&body) {
        Ok(message) => message,
        Err(error) => return protocol_error_response(error),
    };
    let Ok(viewer) =
        crate::livecell::viewer_grants::ctx_viewer_async(&ctx, message.guard.as_deref()).await
    else {
        return crate::livecell::identity_unavailable().into_response();
    };
    let dead_page = (
        message.page.clone(),
        message.revision,
        message.event_id.clone(),
    );
    match crate::livecell::handle_detached(runtime, commands, message, &viewer).await {
        Ok(encoded) => json_bytes(StatusCode::OK, encoded.bytes),
        Err(RuntimeError::PageNotFound) if runtime.is_recovery_enabled() => {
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
) -> kxed_core::http::response::Response {
    match forward.locate(&probe.page) {
        Locality::Local => target.local(ctx, body).await,
        Locality::Gone => {
            // Gone 时 owner 侧 handler 尚未运行，只有 recovery 开启才能转成重挂。
            if forward.is_recovery_enabled() {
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
) -> Result<Vec<u8>, Box<kxed_core::http::response::Response>> {
    let raw = String::from_utf8(body)
        .map_err(|_| Box::new(protocol_error_response(ProtocolError::InvalidOperations)))?;
    let raw = RawValue::from_string(raw)
        .map_err(|_| Box::new(protocol_error_response(ProtocolError::InvalidOperations)))?;
    serde_json::to_vec(&LcMessage {
        session: session.map(str::to_string),
        body: raw,
        locale: locale.map(ToString::to_string),
        region_patch: kxed_livecell::current_client_region_patch_cap(),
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
) -> kxed_core::http::response::Response {
    // 转发命令体受 mesh 单帧上限约束：超限在传输层会退化成 503，直接返回与本地一致的 413 让浏览器停止重试。
    if payload.len() > MAX_MESH_PAYLOAD {
        return protocol_error_response(ProtocolError::MessageTooLarge {
            limit: MAX_MESH_PAYLOAD,
        });
    }
    let Ok(viewer) =
        crate::livecell::viewer_grants::ctx_viewer_async(&ctx, probe.guard.as_deref()).await
    else {
        return crate::livecell::identity_unavailable().into_response();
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
            if forward.is_recovery_enabled() {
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

/// 以占位 page 发来的重挂：可缓存首屏在浏览器第一条命令之前的首次挂载。
fn attach_probe(body: &[u8]) -> bool {
    serde_json::from_slice::<MessageProbe>(body)
        .is_ok_and(|probe| probe.kind == ClientKind::Remount && probe.page == DETACHED_PAGE)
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
    /// 合成的 Remount 信号必须回显它：浏览器靠 event_id 让在途命令失败，否则 remount 命令无法发出。
    #[serde(default)]
    pub event_id: String,
}
