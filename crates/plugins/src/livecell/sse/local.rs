//! 本地 SSE 推送循环：首帧下发、`Last-Event-ID` 回放、实时推送、凭据复查与同节点热重绑。

use super::access::{AccessOutcome, SseAccess};
use super::rebind::{apply_rebind, LocalRebindTarget, RebindRequest, StreamRegistration};
use super::writer::{SseWriteError, SseWriter};
use crate::livecell::forward::expired_response_body;
use crate::livecell::socket::rebind::ConnectionLease;
use crate::livecell::socket::{Echo, ForwardSlot};
use crate::livecell::with_turn_auth_caches;
use kxed_livecell::{
    ClientKind, ClientMessage, ConnectOutcome, ConnectedPage, LivecellRuntime, PushReplay,
    RuntimeError, ServerMessage, Viewer,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};

pub(crate) struct LocalStreamArgs {
    pub(crate) writer: SseWriter,
    pub(crate) runtime: Arc<LivecellRuntime>,
    pub(crate) forward_slot: Arc<ForwardSlot>,
    pub(crate) viewer: Viewer,
    pub(crate) access: SseAccess,
    pub(crate) message: ClientMessage,
    pub(crate) last_event_id: Option<Result<u64, ()>>,
    pub(crate) rebind_rx: mpsc::Receiver<RebindRequest>,
    pub(crate) _registration: StreamRegistration,
}

pub(crate) async fn run_local(args: LocalStreamArgs) {
    let LocalStreamArgs {
        writer,
        runtime,
        forward_slot,
        viewer,
        mut access,
        message,
        last_event_id,
        mut rebind_rx,
        _registration,
    } = args;
    let (page_id, revision, event_id) = (
        message.page.clone(),
        message.revision,
        message.event_id.clone(),
    );
    let outcome = match with_turn_auth_caches(runtime.connect(message, &viewer)).await {
        Ok(outcome) => outcome,
        Err(error) => {
            send_connect_error(&writer, &page_id, revision, &event_id, error).await;
            return;
        }
    };
    let connected = match outcome {
        ConnectOutcome::Remount(signal) => {
            let _ = send_server_message(&writer, None, &signal).await;
            return;
        }
        ConnectOutcome::Attached(connected) => connected,
        _ => return,
    };
    let mut lease = ConnectionLease {
        runtime: runtime.clone(),
        session: connected.session.clone(),
        page: connected.page.clone(),
    };
    let ConnectedPage {
        mut page,
        mut session,
        response,
        mut receiver,
    } = connected;
    let mut revision = response.revision;
    let mut event_id = response.event_id.clone().unwrap_or_default();
    let initial_seq = runtime.current_push_seq(&session).unwrap_or(0);
    let connect_id = if last_event_id.is_none() && initial_seq > 0 {
        Some(initial_seq)
    } else {
        None
    };
    if send_server_message(&writer, connect_id, &response)
        .await
        .is_err()
    {
        return;
    }
    let mut last_sent_seq = match replay_missed(
        &writer,
        &runtime,
        &session,
        &page,
        &viewer,
        &event_id,
        last_event_id,
        initial_seq,
    )
    .await
    {
        Ok(seq) => seq,
        Err(()) => return,
    };
    let period = (runtime.config().connection_idle_timeout / 3).max(Duration::from_millis(10));
    let mut keepalive = tokio::time::interval(period);
    keepalive.tick().await;
    loop {
        tokio::select! {
            _ = keepalive.tick() => {
                if !matches!(access.authorize(&writer, &page).await, AccessOutcome::Authorized) {
                    return;
                }
                if runtime.touch_connection(&session, &page).is_err() {
                    return;
                }
            }
            push = receiver.recv() => match push {
                Ok(push) if !push.applies_to(&page) || push.seq() <= last_sent_seq => {}
                Ok(push) if !push.is_lagged() => {
                    if !matches!(access.authorize(&writer, &page).await, AccessOutcome::Authorized) {
                        return;
                    }
                    let response = with_turn_auth_caches(async {
                        runtime.touch_connection(&session, &page)?;
                        runtime.push_response(&session, &page, &viewer, &push).await
                    })
                    .await;
                    let Ok(response) = response else {
                        return;
                    };
                    revision = response.revision;
                    last_sent_seq = push.seq();
                    if send_server_message(&writer, Some(last_sent_seq), &response).await.is_err() {
                        return;
                    }
                }
                Ok(push) => {
                    if !matches!(access.authorize(&writer, &page).await, AccessOutcome::Authorized) {
                        return;
                    }
                    last_sent_seq = push.seq();
                    let response = with_turn_auth_caches(
                        runtime.lagged_response(&session, &page, &viewer, &event_id),
                    )
                    .await;
                    let Ok(response) = response else {
                        return;
                    };
                    revision = response.revision;
                    if send_server_message(&writer, Some(last_sent_seq), &response).await.is_err() {
                        return;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    if !matches!(access.authorize(&writer, &page).await, AccessOutcome::Authorized) {
                        return;
                    }
                    let response = with_turn_auth_caches(
                        runtime.lagged_response(&session, &page, &viewer, &event_id),
                    )
                    .await;
                    let Ok(response) = response else {
                        return;
                    };
                    revision = response.revision;
                    if send_server_message(&writer, None, &response).await.is_err() {
                        return;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => return,
            },
            Some(request) = rebind_rx.recv() => {
                let target = LocalRebindTarget {
                    access: &mut access,
                    lease: &mut lease,
                    session: &mut session,
                    page: &mut page,
                    receiver: &mut receiver,
                    revision: &mut revision,
                    event_id: &mut event_id,
                    last_sent_seq: &mut last_sent_seq,
                };
                if !apply_rebind(&writer, &runtime, &forward_slot, &viewer, request, target).await {
                    return;
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn replay_missed(
    writer: &SseWriter,
    runtime: &LivecellRuntime,
    session: &str,
    page: &str,
    viewer: &Viewer,
    event_id: &str,
    last_event_id: Option<Result<u64, ()>>,
    initial_seq: u64,
) -> Result<u64, ()> {
    let Some(parsed) = last_event_id else {
        return Ok(initial_seq);
    };
    let Ok(last_seq) = parsed else {
        let lagged =
            with_turn_auth_caches(runtime.lagged_response(session, page, viewer, event_id))
                .await
                .map_err(|_| ())?;
        send_server_message(writer, None, &lagged)
            .await
            .map_err(|_| ())?;
        return Ok(runtime.current_push_seq(session).unwrap_or(initial_seq));
    };
    match runtime.replay_pushes(session, page, last_seq) {
        Ok(PushReplay::Events(events)) => {
            let mut latest = last_seq;
            for push in events {
                let response =
                    with_turn_auth_caches(runtime.push_response(session, page, viewer, &push))
                        .await
                        .map_err(|_| ())?;
                latest = push.seq();
                send_server_message(writer, Some(latest), &response)
                    .await
                    .map_err(|_| ())?;
            }
            Ok(latest)
        }
        Ok(PushReplay::Lagged) => {
            let lagged =
                with_turn_auth_caches(runtime.lagged_response(session, page, viewer, event_id))
                    .await
                    .map_err(|_| ())?;
            send_server_message(writer, None, &lagged)
                .await
                .map_err(|_| ())?;
            Ok(runtime.current_push_seq(session).unwrap_or(initial_seq))
        }
        Err(_) => Err(()),
    }
}

pub(crate) async fn send_server_message(
    writer: &SseWriter,
    seq: Option<u64>,
    message: &ServerMessage,
) -> Result<(), SseWriteError> {
    let payload = serde_json::to_string(message).map_err(|_| SseWriteError)?;
    match seq {
        Some(id) => {
            writer
                .send_event_with_id(&id.to_string(), None, payload)
                .await
        }
        None => writer.send_data(payload).await,
    }
}

pub(crate) async fn send_connect_error(
    writer: &SseWriter,
    page: &str,
    revision: u64,
    event_id: &str,
    error: RuntimeError,
) {
    if matches!(error, RuntimeError::PageNotFound) {
        let body = expired_response_body(page, revision, event_id);
        let _ = writer.send_data(String::from_utf8_lossy(&body)).await;
        return;
    }
    let echo = Echo::new(page, revision, event_id);
    if let Some(body) = echo.rejection(ClientKind::Connect, &error) {
        let _ = writer.send_data(String::from_utf8_lossy(&body)).await;
    }
}
