use super::access::Access;
use super::chunks;
use super::frames::send;
use super::{Echo, ForwardSlot};
use crate::livecell::forward::{expired_response_body, gone_response_body};
use crate::livecell::placement::Locality;
use crate::livecell::{runtime_app_error, with_turn_auth_caches};
use kxed_core::{AppErr, Ws};
use kxed_livecell::{
    ClientKind, ClientMessage, ConnectOutcome, LivecellRuntime, RuntimeError, SessionPush, Viewer,
};
use std::ops::ControlFlow;
use std::sync::Arc;
use tokio::sync::broadcast;

pub(crate) struct ConnectionLease {
    pub(crate) runtime: Arc<LivecellRuntime>,
    pub(crate) session: String,
    pub(crate) page: String,
}

impl Drop for ConnectionLease {
    fn drop(&mut self) {
        self.runtime.disconnect(&self.session, &self.page);
    }
}

/// 已连接 WS 上遇到死 page：recovery 开启时下发 Remount 信号并正常关闭，关闭时下发 `page_gone` 停止浏览器重连。
pub(super) async fn send_page_gone(
    socket: &Ws,
    runtime: &LivecellRuntime,
    page: &str,
    revision: u64,
    event_id: &str,
) -> Result<(), AppErr> {
    let body = if runtime.is_recovery_enabled() {
        gone_response_body(page, revision, Some(event_id))
    } else {
        expired_response_body(page, revision, event_id)
    };
    chunks::send_body(socket, runtime, &body).await.map(drop)
}

pub(super) async fn send_connect_error(
    socket: &Ws,
    runtime: &LivecellRuntime,
    page: &str,
    revision: u64,
    event_id: &str,
    error: RuntimeError,
) -> Result<(), AppErr> {
    if matches!(error, RuntimeError::PageNotFound) {
        tracing::warn!(
            target: "kxed::livecell",
            page = %page,
            reason = "page_not_found",
            "livecell websocket connect rejected: page not found"
        );
        let body = expired_response_body(page, revision, event_id);
        return chunks::send_body(socket, runtime, &body).await.map(drop);
    }
    let reason = match &error {
        RuntimeError::Unauthorized => "unauthorized",
        RuntimeError::Forbidden => "forbidden",
        RuntimeError::Busy { .. } => "busy",
        RuntimeError::Revision { .. } => "revision_conflict",
        _ => "connect_rejected",
    };
    tracing::warn!(
        target: "kxed::livecell",
        page = %page,
        reason,
        error = %error,
        "livecell websocket connect rejected"
    );
    let echo = Echo::new(page, revision, event_id);
    let Some(body) = echo.rejection(ClientKind::Connect, &error) else {
        return Err(runtime_app_error(error));
    };
    chunks::send_body(socket, runtime, &body).await.map(drop)
}

pub(super) struct RebindState<'a> {
    pub(super) access: &'a mut Access,
    pub(super) page: &'a mut String,
    pub(super) session: &'a mut String,
    pub(super) receiver: &'a mut broadcast::Receiver<SessionPush>,
    pub(super) revision: &'a mut u64,
    pub(super) lease: &'a mut ConnectionLease,
}

/// 在同一条已打开的本地 WebSocket 上处理新的 `connect` 帧，切换订阅与推送目标 page 而不断开 TCP/TLS。
pub(super) async fn handle(
    socket: &Ws,
    runtime: &Arc<LivecellRuntime>,
    forward_slot: &Arc<ForwardSlot>,
    viewer: &Viewer,
    message: ClientMessage,
    state: RebindState<'_>,
) -> Result<ControlFlow<()>, AppErr> {
    // guard 变化或集群模式下新页归属其他节点时关闭当前连接，由浏览器按新上下文重建路由。
    if message.guard.as_deref() != viewer.guard() {
        return Ok(ControlFlow::Break(()));
    }
    if let Some(forward) = forward_slot.get() {
        if !matches!(forward.locate(&message.page), Locality::Local) {
            return Ok(ControlFlow::Break(()));
        }
    }
    let (target_page, target_revision, event_id) = (
        message.page.clone(),
        message.revision,
        message.event_id.clone(),
    );
    let echo = Echo::new(&target_page, target_revision, &event_id);
    let outcome = with_turn_auth_caches(async {
        state
            .access
            .activity(socket, runtime.as_ref(), echo)
            .await?;
        Ok::<_, AppErr>(runtime.connect(message, viewer).await)
    })
    .await?;
    match outcome {
        Ok(ConnectOutcome::Attached(next)) => {
            if next.page != *state.page || next.session != *state.session {
                runtime.disconnect(state.session, state.page);
            }
            state.lease.session.clone_from(&next.session);
            state.lease.page.clone_from(&next.page);
            *state.session = next.session;
            *state.page = next.page;
            *state.receiver = next.receiver;
            *state.revision = next.response.revision;
            send(socket, runtime.as_ref(), &next.response).await
        }
        Ok(ConnectOutcome::Remount(signal)) => {
            let _ = send(socket, runtime.as_ref(), &signal).await?;
            Ok(ControlFlow::Break(()))
        }
        Ok(_) => Ok(ControlFlow::Break(())),
        Err(RuntimeError::PageNotFound) => {
            let body = expired_response_body(&target_page, target_revision, &event_id);
            let _ = chunks::send_body(socket, runtime.as_ref(), &body).await?;
            Ok(ControlFlow::Break(()))
        }
        Err(error @ RuntimeError::Revision { .. }) => {
            let Some(body) = echo.rejection(ClientKind::Connect, &error) else {
                return Err(runtime_app_error(error));
            };
            chunks::send_body(socket, runtime.as_ref(), &body).await
        }
        Err(error) => {
            let Some(body) = echo.rejection(ClientKind::Connect, &error) else {
                return Err(runtime_app_error(error));
            };
            let _ = chunks::send_body(socket, runtime.as_ref(), &body).await?;
            Ok(ControlFlow::Break(()))
        }
    }
}
