use super::{build_inbound_scope, run_in_inbound_scope, try_acquire_inbound, InboundGuard};
use crate::mesh::error::{MeshError, RemoteError};
use crate::mesh::protocol::{ensure_frame_fits, MeshFrame};
use crate::mesh::session::{PeerSession, SessionContext};
use crate::mesh::stream::{MeshStream, StreamEvent};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub(super) fn handle_call(
    session: &PeerSession,
    ctx: &SessionContext,
    id: u64,
    method: String,
    payload: Vec<u8>,
    deadline_ms: u64,
    meta: Vec<(String, String)>,
) {
    let Some(handler) = ctx.handlers.get_call(&method) else {
        let _ = session.shared.frame_tx.try_send(MeshFrame::Reply {
            id,
            result: Err(RemoteError::not_found(&method)),
        });
        return;
    };
    if !ctx
        .handlers
        .is_peer_allowed(&method, &session.shared.peer_slug)
    {
        tracing::warn!(
            target: "kxed::mesh",
            method = %method,
            peer = %session.shared.peer_slug,
            "mesh call rejected by method peer ACL"
        );
        metrics::counter!("kxed_mesh_calls_total", "direction" => "inbound", "outcome" => "forbidden")
            .increment(1);
        let _ = session.shared.frame_tx.try_send(MeshFrame::Reply {
            id,
            result: Err(RemoteError::peer_forbidden(
                &session.shared.peer_slug,
                &method,
            )),
        });
        return;
    }
    if !try_acquire_inbound(&session.shared) {
        let _ = session.shared.frame_tx.try_send(MeshFrame::Reply {
            id,
            result: Err(RemoteError::overloaded()),
        });
        return;
    }

    let cancel = CancellationToken::new();
    session
        .shared
        .inbound_tasks
        .lock()
        .insert(id, cancel.clone());
    let shared = Arc::clone(&session.shared);
    let method_name = method;
    let timeout = if deadline_ms == 0 {
        Duration::from_secs(60)
    } else {
        Duration::from_millis(deadline_ms)
    };
    let (caller, req_ctx, span) = build_inbound_scope(session, ctx, meta, Some(timeout));

    tokio::spawn(async move {
        let _guard = InboundGuard {
            shared: Arc::clone(&shared),
            id,
        };
        let result = tokio::select! {
            () = cancel.cancelled() => {
                metrics::counter!("kxed_mesh_calls_total", "direction" => "inbound", "outcome" => "cancelled")
                    .increment(1);
                return;
            }
            outcome = tokio::time::timeout(
                timeout,
                run_in_inbound_scope(req_ctx, span, handler(caller, payload)),
            ) => {
                match outcome {
                    Ok(Ok(bytes)) => {
                        metrics::counter!("kxed_mesh_calls_total", "direction" => "inbound", "outcome" => "ok")
                            .increment(1);
                        Ok(bytes)
                    }
                    Ok(Err(err)) => {
                        metrics::counter!("kxed_mesh_calls_total", "direction" => "inbound", "outcome" => "error")
                            .increment(1);
                        Err(err)
                    }
                    Err(_) => {
                        metrics::counter!("kxed_mesh_calls_total", "direction" => "inbound", "outcome" => "timeout")
                            .increment(1);
                        Err(RemoteError {
                            code: "mesh_timeout".to_owned(),
                            status: 504,
                            message: "remote handler exceeded deadline".to_owned(),
                            not_executed: false,
                        })
                    }
                }
            }
        };
        let mut reply = MeshFrame::Reply { id, result };
        // 超限回复若原样发送会被写端丢弃（调用方干等到超时），改成显式错误回复，会话保持可用。
        if let Err(MeshError::FrameTooLarge { size, limit }) =
            ensure_frame_fits(&reply, shared.max_frame_bytes)
        {
            tracing::warn!(target: "kxed::mesh", method = %method_name, size, limit, "mesh reply exceeds max_frame_bytes, replying with error");
            reply = MeshFrame::Reply {
                id,
                result: Err(RemoteError::reply_too_large(size, limit)),
            };
        }
        tokio::select! {
            () = shared.closed.cancelled() => {}
            _ = shared.frame_tx.send(reply) => {}
        }
    });
}

pub(super) fn handle_notify(
    session: &PeerSession,
    ctx: &SessionContext,
    id: u64,
    topic: String,
    payload: Vec<u8>,
    ack: bool,
    meta: Vec<(String, String)>,
) {
    let ack_label = if ack { "true" } else { "false" };
    metrics::counter!("kxed_mesh_notifies_total", "direction" => "inbound", "ack" => ack_label)
        .increment(1);
    let Some(handler) = ctx.handlers.get_notify(&topic) else {
        if ack {
            let _ = session.shared.frame_tx.try_send(MeshFrame::Ack {
                id,
                err: Some(RemoteError::not_found(&topic)),
            });
        }
        return;
    };
    if !ctx
        .handlers
        .is_peer_allowed(&topic, &session.shared.peer_slug)
    {
        tracing::warn!(
            target: "kxed::mesh",
            topic = %topic,
            peer = %session.shared.peer_slug,
            "mesh notify rejected by topic peer ACL"
        );
        if ack {
            let _ = session.shared.frame_tx.try_send(MeshFrame::Ack {
                id,
                err: Some(RemoteError::peer_forbidden(
                    &session.shared.peer_slug,
                    &topic,
                )),
            });
        }
        return;
    }
    if !try_acquire_inbound(&session.shared) {
        if ack {
            let _ = session.shared.frame_tx.try_send(MeshFrame::Ack {
                id,
                err: Some(RemoteError::overloaded()),
            });
        }
        return;
    }

    let cancel = CancellationToken::new();
    session
        .shared
        .inbound_tasks
        .lock()
        .insert(id, cancel.clone());
    let shared = Arc::clone(&session.shared);
    let (caller, req_ctx, span) = build_inbound_scope(session, ctx, meta, None);

    tokio::spawn(async move {
        let _guard = InboundGuard {
            shared: Arc::clone(&shared),
            id,
        };
        let outcome = tokio::select! {
            () = cancel.cancelled() => return,
            res = run_in_inbound_scope(req_ctx, span, handler(caller, payload)) => res,
        };
        if ack {
            tokio::select! {
                () = shared.closed.cancelled() => {}
                _ = shared.frame_tx.send(MeshFrame::Ack {
                    id,
                    err: outcome.err(),
                }) => {}
            }
        }
    });
}

pub(super) fn handle_stream_open(
    session: &PeerSession,
    ctx: &SessionContext,
    id: u64,
    method: String,
    payload: Vec<u8>,
    initial_credits: u32,
    meta: Vec<(String, String)>,
) {
    metrics::counter!("kxed_mesh_streams_total", "direction" => "inbound").increment(1);
    let Some(handler) = ctx.handlers.get_stream(&method) else {
        let _ = session.shared.frame_tx.try_send(MeshFrame::StreamClose {
            id,
            err: Some(RemoteError::not_found(&method)),
        });
        return;
    };
    if !ctx
        .handlers
        .is_peer_allowed(&method, &session.shared.peer_slug)
    {
        tracing::warn!(
            target: "kxed::mesh",
            method = %method,
            peer = %session.shared.peer_slug,
            "mesh stream rejected by method peer ACL"
        );
        let _ = session.shared.frame_tx.try_send(MeshFrame::StreamClose {
            id,
            err: Some(RemoteError::peer_forbidden(
                &session.shared.peer_slug,
                &method,
            )),
        });
        return;
    }
    if !try_acquire_inbound(&session.shared) {
        let _ = session.shared.frame_tx.try_send(MeshFrame::StreamClose {
            id,
            err: Some(RemoteError::overloaded()),
        });
        return;
    }

    let shared_for_drop = Arc::clone(&session.shared);
    let (stream, entry) = MeshStream::new(
        id,
        session.shared.frame_tx.clone(),
        initial_credits.max(1),
        session.shared.max_frame_bytes,
        Box::new(move || {
            shared_for_drop.streams.lock().remove(&id);
        }),
    );
    session.shared.streams.lock().insert(id, entry);

    let shared = Arc::clone(&session.shared);
    let (caller, req_ctx, span) = build_inbound_scope(session, ctx, meta, None);

    tokio::spawn(async move {
        let _guard = InboundGuard {
            shared: Arc::clone(&shared),
            id,
        };
        if let Err(err) =
            run_in_inbound_scope(req_ctx, span, handler(caller, payload, stream)).await
        {
            let _ = shared
                .frame_tx
                .try_send(MeshFrame::StreamClose { id, err: Some(err) });
        }
    });
}

pub(super) fn handle_cancel(session: &PeerSession, id: u64) {
    if let Some(token) = session.shared.inbound_tasks.lock().remove(&id) {
        token.cancel();
    }
    if let Some(entry) = session.shared.streams.lock().remove(&id) {
        entry.cancel.cancel();
        let _ = entry.inbound_tx.try_send(StreamEvent::Cancelled);
    }
}
