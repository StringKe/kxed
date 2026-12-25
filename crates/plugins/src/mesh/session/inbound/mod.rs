mod handlers;
#[cfg(test)]
mod tests;

use crate::mesh::client::META_TENANT_ID;
use crate::mesh::error::RemoteError;
use crate::mesh::protocol::MeshFrame;
use crate::mesh::session::{PROBE_PING_BIT, PeerSession, SessionContext, SessionShared};
use crate::mesh::stream::StreamEvent;
use crate::mesh::types::MeshCaller;
use handlers::{handle_call, handle_cancel, handle_notify, handle_stream_open};
use kxed_core::{AppCtx, RequestContext, TenantId, TraceContext};
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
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
        let req_ctx = match base.request_context() {
            Some(parent) => match request_id {
                Some(id) => parent.fork_detached_with_id(id, base.app_state(), deadline),
                None => parent.fork_detached(base.app_state(), deadline),
            },
            None => RequestContext::with_options(
                request_id.unwrap_or_default(),
                base.app_state(),
                deadline,
                None,
            ),
        };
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
pub(crate) fn dispatch_frame(session: &PeerSession, ctx: &SessionContext, frame: MeshFrame) {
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
            if (seq & PROBE_PING_BIT) != 0 {
                session.complete_probe(seq);
            } else {
                session.record_pong(seq);
            }
        }
        MeshFrame::Drain => {
            session.shared.peer_draining.store(true, Ordering::Release);
            if let Some(notify) = &session.shared.peer_drain_notify {
                notify.notify_waiters();
            }
            metrics::counter!("kxed_mesh_drains_total", "direction" => "inbound").increment(1);
        }
        MeshFrame::Hello(_) | MeshFrame::HelloReject { .. } => {}
    }
}

pub(super) fn try_acquire_inbound(shared: &SessionShared) -> bool {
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

pub(super) struct InboundGuard {
    pub(super) shared: Arc<SessionShared>,
    pub(super) id: u64,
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

pub(super) fn build_inbound_scope(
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

pub(super) async fn run_in_inbound_scope<F, T>(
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
