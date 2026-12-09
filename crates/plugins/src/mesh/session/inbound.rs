use crate::mesh::client::META_TENANT_ID;
use crate::mesh::error::RemoteError;
use crate::mesh::protocol::MeshFrame;
use crate::mesh::session::{PeerSession, SessionContext, SessionShared};
use crate::mesh::stream::{MeshStream, StreamEvent};
use crate::mesh::types::MeshCaller;
use kxed_core::{AppCtx, RequestContext, TenantId, TraceContext};
use std::future::Future;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use tracing::Instrument as _;

/// 从入站 `meta` 与超时预算派生绑定 `request_id`、`tenant` 与 `deadline` 的 `AppCtx`。
fn build_inbound_ctx(
    base: &AppCtx,
    meta: &[(String, String)],
    timeout: Option<Duration>,
) -> AppCtx {
    let request_id = meta
        .iter()
        .rev()
        .find(|(k, _)| k == "x-request-id")
        .map(|(_, v)| v.as_str());
    let tenant = meta
        .iter()
        .rev()
        .find(|(k, _)| k == META_TENANT_ID)
        .and_then(|(_, v)| TenantId::trusted(v.clone()).ok());
    let deadline = timeout.map(|duration| Instant::now() + duration);

    let mut ctx = if request_id.is_some() || tenant.is_some() || deadline.is_some() {
        let req_id = request_id
            .or_else(|| base.request_context().map(RequestContext::request_id))
            .unwrap_or_default();
        let req_ctx = RequestContext::with_options(req_id, base.app_state(), deadline, None);
        base.rescoped(req_ctx, tenant)
    } else {
        base.clone()
    };
    if let Some(deadline) = deadline {
        ctx = ctx.with_deadline(deadline);
    }
    ctx
}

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

fn build_inbound_scope(
    session: &PeerSession,
    ctx: &SessionContext,
    meta: Vec<(String, String)>,
    timeout: Option<Duration>,
) -> (MeshCaller, Option<RequestContext>, tracing::Span) {
    let inbound_ctx = build_inbound_ctx(&ctx.app_ctx, &meta, timeout);
    let req_ctx = inbound_ctx.request_context().cloned();
    let caller = MeshCaller::new(
        session.peer_slug().to_owned(),
        session.instance_id().to_owned(),
        meta,
        inbound_ctx,
    );
    let parent_span = caller
        .traceparent
        .as_deref()
        .and_then(TraceContext::from_traceparent)
        .and_then(|parent| kxed_core::trace::instrument(&parent, "mesh.handle"))
        .unwrap_or_else(|| {
            tracing::info_span!(
                "mesh.handle",
                peer = %caller.peer_slug,
                request_id = caller.request_id.as_deref().unwrap_or("")
            )
        });
    (caller, req_ctx, parent_span)
}

async fn run_in_inbound_scope<F, T>(
    req_ctx: Option<RequestContext>,
    span: tracing::Span,
    fut: F,
) -> T
where
    F: Future<Output = T>,
{
    async move {
        match req_ctx {
            Some(request) => kxed_core::audit::within_request(request, fut).await,
            None => fut.await,
        }
    }
    .instrument(span)
    .await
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

fn handle_cancel(session: &PeerSession, id: u64) {
    if let Some(token) = session.shared.inbound_tasks.lock().remove(&id) {
        token.cancel();
    }
    if let Some(entry) = session.shared.streams.lock().remove(&id) {
        entry.cancel.cancel();
        let _ = entry.inbound_tx.try_send(StreamEvent::Cancelled);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::config::MeshConfig;
    use crate::mesh::handlers::MeshHandlers;
    use crate::mesh::registry::MeshRegistry;
    use crate::mesh::types::MeshDirection;
    use kxed_core::plugin::AppState;
    use kxed_core::TenantSource;
    use parking_lot::Mutex;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
    use tokio::sync::{mpsc, Notify};

    #[tokio::test]
    async fn inbound_call_and_notify_restore_request_scope_and_caller_ctx() {
        let (frame_tx, mut frame_rx) = mpsc::channel(16);
        let shared = Arc::new(SessionShared {
            session_id: 1,
            peer_slug: "orders".to_owned(),
            instance_id: "inst-1".to_owned(),
            direction: MeshDirection::Inbound,
            max_frame_bytes: 64 * 1024,
            max_in_flight: 16,
            stream_initial_credits: 16,
            next_stream_id: AtomicU64::new(1),
            peer_draining: AtomicBool::new(false),
            in_flight: AtomicUsize::new(0),
            ewma_rtt_us: AtomicU64::new(0),
            pending_ping: Mutex::new(None),
            frame_tx,
            pending_calls: Mutex::new(HashMap::new()),
            pending_acks: Mutex::new(HashMap::new()),
            streams: Mutex::new(HashMap::new()),
            inbound_tasks: Mutex::new(HashMap::new()),
            closed: CancellationToken::new(),
            global_in_flight: Arc::new(AtomicUsize::new(0)),
            drain_notify: Arc::new(Notify::new()),
        });
        let session = PeerSession { shared };

        let handlers = Arc::new(MeshHandlers::default());
        let observed = Arc::new(Mutex::new(Vec::<(Option<String>, Option<String>)>::new()));
        let obs_call = Arc::clone(&observed);
        handlers.insert_call("echo", move |caller, _req: ()| {
            let obs = Arc::clone(&obs_call);
            async move {
                let from_scope = kxed_core::audit::current_request_id();
                let from_ctx = caller
                    .ctx()
                    .request_context()
                    .map(|r| r.request_id().to_owned());
                obs.lock().push((from_scope, from_ctx));
                Ok::<(), kxed_core::AppErr>(())
            }
        });
        let obs_notify = Arc::clone(&observed);
        handlers.insert_notify("events.ping", move |caller, _req: ()| {
            let obs = Arc::clone(&obs_notify);
            async move {
                let from_scope = kxed_core::audit::current_request_id();
                let from_ctx = caller
                    .ctx()
                    .request_context()
                    .map(|r| r.request_id().to_owned());
                obs.lock().push((from_scope, from_ctx));
                Ok::<(), kxed_core::AppErr>(())
            }
        });

        let ctx = SessionContext {
            local_slug: "billing".to_owned(),
            local_instance_id: "billing-1".to_owned(),
            expected_peer_slug: None,
            config: Arc::new(MeshConfig::default()),
            handlers,
            registry: Arc::new(MeshRegistry::default()),
            app_ctx: AppCtx::new(AppState::default()),
            stop: CancellationToken::new(),
        };
        let tp = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
        let payload = crate::mesh::protocol::encode_payload(&()).unwrap();
        dispatch_frame(
            &session,
            &ctx,
            MeshFrame::Call {
                id: 1,
                method: "echo".to_owned(),
                payload: payload.clone(),
                deadline_ms: 5_000,
                meta: vec![
                    ("x-request-id".to_owned(), "req-mesh-call-1".to_owned()),
                    ("traceparent".to_owned(), tp.to_owned()),
                ],
            },
        );
        let reply = frame_rx.recv().await.expect("call reply");
        assert!(matches!(reply, MeshFrame::Reply { id: 1, result: Ok(_) }));

        dispatch_frame(
            &session,
            &ctx,
            MeshFrame::Notify {
                id: 2,
                topic: "events.ping".to_owned(),
                payload,
                ack: true,
                meta: vec![
                    ("x-request-id".to_owned(), "req-mesh-notify-2".to_owned()),
                    ("traceparent".to_owned(), tp.to_owned()),
                ],
            },
        );
        let ack = frame_rx.recv().await.expect("notify ack");
        assert!(matches!(ack, MeshFrame::Ack { id: 2, err: None }));

        assert_eq!(
            observed.lock().as_slice(),
            &[
                (
                    Some("req-mesh-call-1".to_owned()),
                    Some("req-mesh-call-1".to_owned()),
                ),
                (
                    Some("req-mesh-notify-2".to_owned()),
                    Some("req-mesh-notify-2".to_owned()),
                ),
            ]
        );
    }

    #[test]
    fn build_inbound_ctx_restores_tenant_request_id_and_deadline() {
        let base = AppCtx::new(AppState::default());
        let meta = vec![
            ("x-request-id".to_owned(), "req-99".to_owned()),
            (META_TENANT_ID.to_owned(), "tenant-x".to_owned()),
        ];
        let ctx = build_inbound_ctx(&base, &meta, Some(Duration::from_secs(5)));
        assert_eq!(ctx.tenant_id().unwrap().as_str(), "tenant-x");
        assert_eq!(
            ctx.request_context().map(RequestContext::request_id),
            Some("req-99")
        );
        assert!(ctx.deadline().is_some());
    }
}
