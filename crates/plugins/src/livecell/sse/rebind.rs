//! 同节点 SSE 热重绑：通过 `X-Livecell-Stream-Id` 定位活跃流并零重连切绑新 page；跨节点或切绑失败时优雅关闭，由客户端重连。

use super::access::{AccessOutcome, SseAccess};
use super::local::{send_connect_error, send_server_message};
use super::writer::SseWriter;
use super::{extract_connect_message, header_value, parse_client_viewer, HEADER_STREAM_ID};
use crate::livecell::placement::Locality;
use crate::livecell::socket::rebind::ConnectionLease;
use crate::livecell::socket::ForwardSlot;
use crate::livecell::with_turn_auth_caches;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use kxed_core::AppCtx;
use kxed_livecell::{ClientMessage, ConnectOutcome, LivecellRuntime, SessionPush, Viewer};
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{broadcast, mpsc, oneshot};

pub(crate) struct RebindRequest {
    pub(crate) message: ClientMessage,
    pub(crate) viewer: Viewer,
    pub(crate) reply: oneshot::Sender<RebindResult>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RebindResult {
    Rebound,
    ReconnectRequired,
}

/// 本节点活跃 SSE 流注册表；流结束时由 [`StreamRegistration`] 自动清理，防止泄漏。
#[derive(Clone, Default)]
pub(crate) struct SseStreams {
    next_id: Arc<AtomicU64>,
    entries: Arc<Mutex<HashMap<String, mpsc::Sender<RebindRequest>>>>,
}

pub(crate) struct StreamRegistration {
    id: String,
    entries: Arc<Mutex<HashMap<String, mpsc::Sender<RebindRequest>>>>,
}

impl StreamRegistration {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }
}

impl Drop for StreamRegistration {
    fn drop(&mut self) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
    }
}

impl SseStreams {
    pub(crate) fn register(&self) -> (StreamRegistration, mpsc::Receiver<RebindRequest>) {
        let seq = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let id = format!("sse-{seq:016x}");
        let (tx, rx) = mpsc::channel(4);
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.clone(), tx);
        let guard = StreamRegistration {
            id,
            entries: Arc::clone(&self.entries),
        };
        (guard, rx)
    }

    fn sender(&self, stream_id: &str) -> Option<mpsc::Sender<RebindRequest>> {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(stream_id)
            .cloned()
    }
}

pub(crate) async fn handle_rebind(
    runtime: Arc<LivecellRuntime>,
    forward_slot: Arc<ForwardSlot>,
    streams: SseStreams,
    ctx: AppCtx,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    let Some(stream_id) = header_value(&headers, HEADER_STREAM_ID) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "rebound": false, "reason": "missing_stream_id" })),
        )
            .into_response();
    };
    let message = match extract_connect_message(&headers) {
        Ok(message) => message,
        Err(response) => return *response,
    };
    let (viewer, _checked, mut access) = match parse_client_viewer(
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
    if let Err(error) = access.refresh().await {
        return (
            error.status(),
            Json(json!({ "rebound": false, "reason": "unauthorized" })),
        )
            .into_response();
    }
    let Some(tx) = streams.sender(stream_id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "rebound": false, "reason": "stream_not_found" })),
        )
            .into_response();
    };
    if let Some(forward) = forward_slot.get() {
        if !matches!(forward.locate(&message.page), Locality::Local) {
            let (reply_tx, reply_rx) = oneshot::channel();
            let _ = tx
                .send(RebindRequest {
                    message,
                    viewer,
                    reply: reply_tx,
                })
                .await;
            let _ = reply_rx.await;
            return (
                StatusCode::CONFLICT,
                Json(json!({ "rebound": false, "reason": "reconnect_required" })),
            )
                .into_response();
        }
    }
    let (reply_tx, reply_rx) = oneshot::channel();
    if tx
        .send(RebindRequest {
            message,
            viewer,
            reply: reply_tx,
        })
        .await
        .is_err()
    {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "rebound": false, "reason": "stream_closed" })),
        )
            .into_response();
    }
    match reply_rx.await {
        Ok(RebindResult::Rebound) => {
            (StatusCode::OK, Json(json!({ "rebound": true }))).into_response()
        }
        _ => (
            StatusCode::CONFLICT,
            Json(json!({ "rebound": false, "reason": "reconnect_required" })),
        )
            .into_response(),
    }
}

pub(crate) struct LocalRebindTarget<'a> {
    pub(crate) access: &'a mut SseAccess,
    pub(crate) lease: &'a mut ConnectionLease,
    pub(crate) session: &'a mut String,
    pub(crate) page: &'a mut String,
    pub(crate) receiver: &'a mut broadcast::Receiver<SessionPush>,
    pub(crate) revision: &'a mut u64,
    pub(crate) event_id: &'a mut String,
    pub(crate) last_sent_seq: &'a mut u64,
}

/// 在活跃本地 SSE 流上执行同节点热重绑；返回 `false` 表示应立即优雅关闭流让客户端重连。
pub(crate) async fn apply_rebind(
    writer: &SseWriter,
    runtime: &Arc<LivecellRuntime>,
    forward_slot: &Arc<ForwardSlot>,
    viewer: &Viewer,
    request: RebindRequest,
    target: LocalRebindTarget<'_>,
) -> bool {
    if request.message.guard.as_deref() != viewer.guard() {
        let _ = request.reply.send(RebindResult::ReconnectRequired);
        return false;
    }
    if let Some(forward) = forward_slot.get() {
        if !matches!(forward.locate(&request.message.page), Locality::Local) {
            let _ = request.reply.send(RebindResult::ReconnectRequired);
            return false;
        }
    }
    if !matches!(
        target.access.authorize(writer, &request.message.page).await,
        AccessOutcome::Authorized
    ) {
        let _ = request.reply.send(RebindResult::ReconnectRequired);
        return false;
    }
    let (target_page, target_rev, target_event) = (
        request.message.page.clone(),
        request.message.revision,
        request.message.event_id.clone(),
    );
    let outcome = with_turn_auth_caches(runtime.connect(request.message, &request.viewer)).await;
    match outcome {
        Ok(ConnectOutcome::Attached(next)) => {
            if next.page != *target.page || next.session != *target.session {
                runtime.disconnect(target.session, target.page);
            }
            target.lease.session.clone_from(&next.session);
            target.lease.page.clone_from(&next.page);
            *target.session = next.session;
            *target.page = next.page;
            *target.receiver = next.receiver;
            *target.revision = next.response.revision;
            *target.event_id = next.response.event_id.clone().unwrap_or_default();
            *target.last_sent_seq = runtime.current_push_seq(target.session).unwrap_or(0);
            let id = (*target.last_sent_seq > 0).then_some(*target.last_sent_seq);
            if send_server_message(writer, id, &next.response)
                .await
                .is_err()
            {
                let _ = request.reply.send(RebindResult::ReconnectRequired);
                return false;
            }
            let _ = request.reply.send(RebindResult::Rebound);
            true
        }
        Ok(ConnectOutcome::Remount(signal)) => {
            let _ = send_server_message(writer, None, &signal).await;
            let _ = request.reply.send(RebindResult::ReconnectRequired);
            false
        }
        Ok(_) => {
            let _ = request.reply.send(RebindResult::ReconnectRequired);
            false
        }
        Err(error) => {
            send_connect_error(writer, &target_page, target_rev, &target_event, error).await;
            let _ = request.reply.send(RebindResult::ReconnectRequired);
            false
        }
    }
}
