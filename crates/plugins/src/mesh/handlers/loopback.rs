use super::{MeshHandlerRegistrar, MeshHandlers};
use crate::mesh::client::{MeshClient, MeshRuntime};
use crate::mesh::config::MeshConfig;
use crate::mesh::protocol::MeshFrame;
use crate::mesh::registry::MeshRegistry;
use crate::mesh::session::{dispatch_frame, PeerSession, SessionContext, SessionShared};
use crate::mesh::types::MeshDirection;
use kxed_core::AppCtx;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

/// 进程内的一对对等会话：一侧写出的帧直接交给另一侧的真实入站分发，调用、通知与流都走生产路径，只省掉握手与编解码。
pub(crate) fn test_mesh_loopback_pair(
    slug_a: &str,
    slug_b: &str,
) -> (
    (MeshClient, MeshHandlerRegistrar),
    (MeshClient, MeshHandlerRegistrar),
) {
    let side_a = Side::new(slug_a, slug_b);
    let side_b = Side::new(slug_b, slug_a);
    pump(
        side_a.outbound,
        side_b.session.clone(),
        side_b.context.clone(),
    );
    pump(
        side_b.outbound,
        side_a.session.clone(),
        side_a.context.clone(),
    );
    (
        (side_a.client, MeshHandlerRegistrar::new(side_a.handlers)),
        (side_b.client, MeshHandlerRegistrar::new(side_b.handlers)),
    )
}

/// 一侧本地：它连向对端的会话、写出帧的出口、处理对端来帧所用的上下文与客户端。
struct Side {
    session: PeerSession,
    outbound: mpsc::Receiver<MeshFrame>,
    context: Arc<SessionContext>,
    handlers: MeshHandlers,
    client: MeshClient,
}

impl Side {
    fn new(local: &str, remote: &str) -> Self {
        let config = MeshConfig::default();
        let effective_e2e_mode = config.e2e_mode;
        let local_boot_id = *uuid::Uuid::new_v4().as_bytes();
        let peer_boot_id = *uuid::Uuid::new_v4().as_bytes();
        let (frame_tx, outbound) = mpsc::channel::<MeshFrame>(64);
        let session = PeerSession {
            shared: Arc::new(SessionShared {
                session_id: 1,
                peer_slug: remote.to_owned(),
                instance_id: format!("{remote}-1"),
                boot_id: peer_boot_id,
                dial_slot: None,
                conn_epoch: 0,
                direction: MeshDirection::Outbound,
                max_frame_bytes: config.max_frame_bytes,
                max_in_flight: 64,
                stream_initial_credits: config.stream_initial_credits,
                next_stream_id: AtomicU64::new(1),
                peer_draining: AtomicBool::new(false),
                peer_drain_notify: None,
                in_flight: AtomicUsize::new(0),
                ewma_rtt_us: AtomicU64::new(0),
                pending_ping: Mutex::new(None),
                probe_waiters: Mutex::new(HashMap::new()),
                frame_tx,
                pending_calls: Mutex::new(HashMap::new()),
                pending_acks: Mutex::new(HashMap::new()),
                streams: Mutex::new(HashMap::new()),
                inbound_tasks: Mutex::new(HashMap::new()),
                closed: CancellationToken::new(),
                global_in_flight: Arc::new(AtomicUsize::new(0)),
                drain_notify: Arc::new(Notify::new()),
            }),
        };
        let registry = Arc::new(MeshRegistry::new());
        registry.register(session.clone());
        let handlers = MeshHandlers::default();
        let app_ctx = AppCtx::new(kxed_core::plugin::AppState::default());
        let client = MeshClient::new(
            Some(Arc::new(MeshRuntime {
                local_slug: local.to_owned(),
                local_instance_id: format!("{local}-1"),
                default_call_timeout: Duration::from_secs(5),
                registry: Arc::clone(&registry),
                bound_addr: Arc::new(std::sync::OnceLock::new()),
            })),
            &app_ctx,
        );
        let context = Arc::new(SessionContext {
            local_slug: local.to_owned(),
            local_instance_id: format!("{local}-1"),
            local_boot_id,
            dial_slot: None,
            conn_epoch: 0,
            expected_peer_slug: Some(remote.to_owned()),
            effective_e2e_mode,
            peer_drain_notify: None,
            config: Arc::new(config),
            handlers: Arc::new(handlers.clone()),
            registry,
            app_ctx,
            stop: CancellationToken::new(),
        });
        Self {
            session,
            outbound,
            context,
            handlers,
            client,
        }
    }
}

fn pump(
    mut outbound: mpsc::Receiver<MeshFrame>,
    receiver: PeerSession,
    context: Arc<SessionContext>,
) {
    tokio::spawn(async move {
        while let Some(frame) = outbound.recv().await {
            dispatch_frame(&receiver, &context, frame);
        }
    });
}
