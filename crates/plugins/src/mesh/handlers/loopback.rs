use super::{MeshHandlerRegistrar, MeshHandlers};
use crate::mesh::client::{MeshClient, MeshRuntime};
use crate::mesh::error::RemoteError;
use crate::mesh::protocol::MeshFrame;
use crate::mesh::registry::MeshRegistry;
use crate::mesh::session::{PeerSession, SessionShared};
use crate::mesh::types::{MeshCaller, MeshDirection};
use kxed_core::AppCtx;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

#[allow(dead_code)]
pub(crate) fn test_mesh_loopback_pair(
    slug_a: &str,
    slug_b: &str,
) -> (
    (MeshClient, MeshHandlerRegistrar),
    (MeshClient, MeshHandlerRegistrar),
) {
    let reg_a = Arc::new(MeshRegistry::new());
    let reg_b = Arc::new(MeshRegistry::new());
    let handlers_a = MeshHandlers::default();
    let handlers_b = MeshHandlers::default();
    let ctx_a = AppCtx::new(kxed_core::plugin::AppState::default());
    let ctx_b = AppCtx::new(kxed_core::plugin::AppState::default());

    let wire = |reg: &Arc<MeshRegistry>,
                local: &str,
                remote: &str,
                remote_handlers: MeshHandlers,
                remote_ctx: AppCtx| {
        let (frame_tx, mut frame_rx) = mpsc::channel::<MeshFrame>(64);
        let shared = Arc::new(SessionShared {
            session_id: 1,
            peer_slug: remote.to_owned(),
            instance_id: format!("{remote}-1"),
            direction: MeshDirection::Outbound,
            max_frame_bytes: 64 * 1024,
            max_in_flight: 64,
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
        reg.register(PeerSession {
            shared: Arc::clone(&shared),
        });
        let caller_slug = local.to_owned();
        tokio::spawn(async move {
            while let Some(frame) = frame_rx.recv().await {
                match frame {
                    MeshFrame::Notify {
                        id,
                        topic,
                        payload,
                        ack,
                        meta,
                    } => {
                        let caller = MeshCaller::new(
                            caller_slug.clone(),
                            format!("{caller_slug}-1"),
                            meta,
                            remote_ctx.clone(),
                        );
                        let err = match remote_handlers.get_notify(&topic) {
                            Some(h) => h(caller, payload).await.err(),
                            None => Some(RemoteError::not_found(&topic)),
                        };
                        if ack {
                            if let Some(tx) = shared.pending_acks.lock().remove(&id) {
                                let _ = tx.send(err);
                            }
                        }
                    }
                    MeshFrame::Call {
                        id,
                        method,
                        payload,
                        meta,
                        ..
                    } => {
                        let caller = MeshCaller::new(
                            caller_slug.clone(),
                            format!("{caller_slug}-1"),
                            meta,
                            remote_ctx.clone(),
                        );
                        let res = match remote_handlers.get_call(&method) {
                            Some(h) => h(caller, payload).await,
                            None => Err(RemoteError::not_found(&method)),
                        };
                        if let Some(tx) = shared.pending_calls.lock().remove(&id) {
                            let _ = tx.send(res);
                        }
                    }
                    _ => {}
                }
            }
        });
    };

    wire(&reg_a, slug_a, slug_b, handlers_b.clone(), ctx_b.clone());
    wire(&reg_b, slug_b, slug_a, handlers_a.clone(), ctx_a.clone());

    let client_a = MeshClient::new(
        Some(Arc::new(MeshRuntime {
            local_slug: slug_a.to_owned(),
            local_instance_id: format!("{slug_a}-1"),
            default_call_timeout: Duration::from_secs(5),
            registry: reg_a,
        })),
        &ctx_a,
    );
    let client_b = MeshClient::new(
        Some(Arc::new(MeshRuntime {
            local_slug: slug_b.to_owned(),
            local_instance_id: format!("{slug_b}-1"),
            default_call_timeout: Duration::from_secs(5),
            registry: reg_b,
        })),
        &ctx_b,
    );
    (
        (client_a, MeshHandlerRegistrar::new(handlers_a)),
        (client_b, MeshHandlerRegistrar::new(handlers_b)),
    )
}
