use crate::mesh::error::RemoteError;
use crate::mesh::protocol::MeshFrame;
use crate::mesh::session::{PeerSession, SessionContext, SessionShared};
use crate::mesh::stream::{MeshStream, StreamEvent};
use crate::mesh::types::MeshCaller;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// 按帧类型分发入站多路复用帧。
pub(super) fn dispatch_frame(session: &PeerSession, ctx: &SessionContext, frame: MeshFrame) {
    match frame {
        MeshFrame::Call {
            id,
            method,
            payload,
            deadline_ms,
            meta,
        } => handle_call(session, ctx, id, method, payload, deadline_ms, meta),
        MeshFrame::Reply { id, result } => {
            if let Some(tx) = session.shared.pending_calls.lock().remove(&id) {
                let _ = tx.send(result);
            }
        }
        MeshFrame::Cancel { id } => handle_cancel(session, id),
        MeshFrame::Notify {
            id,
            topic,
            payload,
            ack,
            meta,
        } => handle_notify(session, ctx, id, topic, payload, ack, meta),
        MeshFrame::Ack { id, err } => {
            if let Some(tx) = session.shared.pending_acks.lock().remove(&id) {
                let _ = tx.send(err);
            }
        }
        MeshFrame::StreamOpen {
            id,
            method,
            payload,
            initial_credits,
            meta,
        } => handle_stream_open(session, ctx, id, method, payload, initial_credits, meta),
        MeshFrame::StreamItem { id, data } => {
            let overflow = {
                let streams = session.shared.streams.lock();
                match streams.get(&id) {
                    Some(entry) => matches!(
                        entry.inbound_tx.try_send(StreamEvent::Item(data)),
                        Err(tokio::sync::mpsc::error::TrySendError::Full(_))
                    ),
                    None => false,
                }
            };
            if overflow {
                if let Some(entry) = session.shared.streams.lock().remove(&id) {
                    entry.cancel.cancel();
                }
                let _ = session.shared.frame_tx.try_send(MeshFrame::StreamClose {
                    id,
                    err: Some(RemoteError {
                        code: "mesh_protocol_failed".to_owned(),
                        status: 502,
                        message: "stream credit window exceeded".to_owned(),
                        not_executed: false,
                    }),
                });
            }
        }
        MeshFrame::StreamCredit { id, credits } => {
            if let Some(entry) = session.shared.streams.lock().get(&id) {
                entry.outbound_credits.add_permits(credits as usize);
            }
        }
        MeshFrame::StreamClose { id, err } => {
            if let Some(entry) = session.shared.streams.lock().get(&id) {
                let _ = entry.inbound_tx.try_send(StreamEvent::Closed(err));
            }
        }
        MeshFrame::Ping { seq } => {
            let _ = session.shared.frame_tx.try_send(MeshFrame::Pong { seq });
        }
        MeshFrame::Pong { seq } => {
            session.record_pong(seq);
        }
        MeshFrame::Drain => {
            session.shared.peer_draining.store(true, Ordering::Release);
            metrics::counter!("kxed_mesh_drains_total", "direction" => "inbound").increment(1);
        }
        MeshFrame::Hello(_) | MeshFrame::HelloReject { .. } => {}
    }
}

fn try_acquire_inbound(shared: &SessionShared) -> bool {
    let mut current = shared.in_flight.load(Ordering::Acquire);
    loop {
        if current >= shared.max_in_flight {
            return false;
        }
        match shared.in_flight.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => {
                shared.global_in_flight.fetch_add(1, Ordering::AcqRel);
                return true;
            }
            Err(observed) => current = observed,
        }
    }
}

struct InboundGuard {
    shared: Arc<SessionShared>,
    id: u64,
}

impl Drop for InboundGuard {
    fn drop(&mut self) {
        self.shared.inbound_tasks.lock().remove(&self.id);
        self.shared.in_flight.fetch_sub(1, Ordering::AcqRel);
        if self.shared.global_in_flight.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.shared.drain_notify.notify_waiters();
        }
    }
}

fn handle_call(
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
    let caller = MeshCaller::new(
        session.peer_slug().to_owned(),
        session.instance_id().to_owned(),
        meta,
        ctx.app_ctx.clone(),
    );

    tokio::spawn(async move {
        let _guard = InboundGuard {
            shared: Arc::clone(&shared),
            id,
        };
        let timeout = if deadline_ms == 0 {
            Duration::from_secs(60)
        } else {
            Duration::from_millis(deadline_ms)
        };
        let result = tokio::select! {
            () = cancel.cancelled() => {
                metrics::counter!("kxed_mesh_calls_total", "direction" => "inbound", "outcome" => "cancelled")
                    .increment(1);
                return;
            }
            outcome = tokio::time::timeout(timeout, handler(caller, payload)) => {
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
        tokio::select! {
            () = shared.closed.cancelled() => {}
            _ = shared.frame_tx.send(MeshFrame::Reply { id, result }) => {}
        }
    });
}

fn handle_notify(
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
    let caller = MeshCaller::new(
        session.peer_slug().to_owned(),
        session.instance_id().to_owned(),
        meta,
        ctx.app_ctx.clone(),
    );

    tokio::spawn(async move {
        let _guard = InboundGuard {
            shared: Arc::clone(&shared),
            id,
        };
        let outcome = tokio::select! {
            () = cancel.cancelled() => return,
            res = handler(caller, payload) => res,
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

fn handle_stream_open(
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
    let caller = MeshCaller::new(
        session.peer_slug().to_owned(),
        session.instance_id().to_owned(),
        meta,
        ctx.app_ctx.clone(),
    );

    tokio::spawn(async move {
        let _guard = InboundGuard {
            shared: Arc::clone(&shared),
            id,
        };
        if let Err(err) = handler(caller, payload, stream).await {
            let _ = shared
                .frame_tx
                .try_send(MeshFrame::StreamClose { id, err: Some(err) });
        }
    });
}

fn handle_cancel(session: &PeerSession, id: u64) {
    if let Some(token) = session.shared.inbound_tasks.lock().remove(&id) {
        token.cancel();
    }
    if let Some(entry) = session.shared.streams.lock().remove(&id) {
        entry.cancel.cancel();
        let _ = entry.inbound_tx.try_send(StreamEvent::Cancelled);
    }
}
