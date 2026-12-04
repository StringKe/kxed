mod dialer;
mod inbound;
mod outbound;

pub(crate) use dialer::drive_dialer;

use crate::mesh::auth::{build_hello, verify_hello};
use crate::mesh::config::MeshConfig;
use crate::mesh::error::{MeshError, RemoteError};
use crate::mesh::handlers::MeshHandlers;
use crate::mesh::protocol::{decode_frame, encode_frame, MeshFrame};
use crate::mesh::registry::MeshRegistry;
use crate::mesh::stream::{StreamEntry, StreamEvent};
use crate::mesh::transport::{TransportReader, TransportWriter};
use crate::mesh::types::MeshDirection;
use kxed_core::AppCtx;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, Notify};
use tokio_util::sync::CancellationToken;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
type PendingCallTx = oneshot::Sender<Result<Vec<u8>, RemoteError>>;
type PendingAckTx = oneshot::Sender<Option<RemoteError>>;

/// 运行单条对等会话所需的本地上下文与配置。
pub(crate) struct SessionContext {
    pub(crate) local_slug: String,
    pub(crate) local_instance_id: String,
    pub(crate) config: Arc<MeshConfig>,
    pub(crate) handlers: Arc<MeshHandlers>,
    pub(crate) registry: Arc<MeshRegistry>,
    pub(crate) app_ctx: AppCtx,
    pub(crate) stop: CancellationToken,
}

/// 单个已握手连接的多路复用状态句柄。
#[derive(Clone)]
pub(crate) struct PeerSession {
    pub(crate) shared: Arc<SessionShared>,
}

pub(crate) struct SessionShared {
    pub(crate) session_id: u64,
    pub(crate) peer_slug: String,
    pub(crate) instance_id: String,
    pub(crate) direction: MeshDirection,
    pub(crate) max_frame_bytes: usize,
    pub(crate) max_in_flight: usize,
    pub(crate) stream_initial_credits: u32,
    pub(crate) next_stream_id: AtomicU64,
    pub(crate) peer_draining: AtomicBool,
    pub(crate) in_flight: AtomicUsize,
    pub(crate) frame_tx: mpsc::Sender<MeshFrame>,
    pub(crate) pending_calls: Mutex<HashMap<u64, PendingCallTx>>,
    pub(crate) pending_acks: Mutex<HashMap<u64, PendingAckTx>>,
    pub(crate) streams: Mutex<HashMap<u64, StreamEntry>>,
    pub(crate) inbound_tasks: Mutex<HashMap<u64, CancellationToken>>,
    pub(crate) closed: CancellationToken,
    pub(crate) global_in_flight: Arc<AtomicUsize>,
    pub(crate) drain_notify: Arc<Notify>,
}

impl PeerSession {
    pub(crate) fn session_id(&self) -> u64 {
        self.shared.session_id
    }

    pub(crate) fn peer_slug(&self) -> &str {
        &self.shared.peer_slug
    }

    pub(crate) fn instance_id(&self) -> &str {
        &self.shared.instance_id
    }

    pub(crate) fn direction(&self) -> MeshDirection {
        self.shared.direction
    }

    pub(crate) fn is_draining(&self) -> bool {
        self.shared.peer_draining.load(Ordering::Acquire)
    }

    pub(crate) fn in_flight(&self) -> usize {
        self.shared.in_flight.load(Ordering::Acquire)
    }

    pub(crate) fn send_drain(&self) {
        let _ = self.shared.frame_tx.try_send(MeshFrame::Drain);
    }

    pub(crate) fn close(&self) {
        self.shared.closed.cancel();
    }

    fn alloc_stream_id(&self) -> u64 {
        self.shared.next_stream_id.fetch_add(2, Ordering::Relaxed)
    }
}

/// 在已建立的底层 WebSocket 上执行双向 Hello 握手并驱动对称多路复用会话直到断开。
pub(crate) async fn run_session(
    mut reader: TransportReader,
    mut writer: TransportWriter,
    direction: MeshDirection,
    ctx: SessionContext,
) -> Result<(), MeshError> {
    let psk = ctx.config.psk.as_ref().ok_or_else(|| MeshError::Config {
        message: "mesh.psk is required".to_owned(),
    })?;
    let local_hello = build_hello(&ctx.local_slug, &ctx.local_instance_id, psk);
    let encoded_hello = encode_frame(&MeshFrame::Hello(local_hello), ctx.config.max_frame_bytes)?;
    writer.send_binary(encoded_hello).await?;

    let peer_bytes = tokio::time::timeout(HANDSHAKE_TIMEOUT, reader.recv_binary())
        .await
        .map_err(|_| MeshError::AuthFailed {
            reason: "hello handshake timed out".to_owned(),
        })??
        .ok_or_else(|| MeshError::AuthFailed {
            reason: "peer closed connection before hello".to_owned(),
        })?;
    let peer_frame = decode_frame(&peer_bytes, ctx.config.max_frame_bytes)?;
    let peer_hello = match peer_frame {
        MeshFrame::Hello(hello) => hello,
        MeshFrame::HelloReject { reason } => {
            metrics::counter!("kxed_mesh_handshakes_total", "result" => "rejected").increment(1);
            writer.close().await;
            return Err(MeshError::AuthFailed { reason });
        }
        _ => {
            metrics::counter!("kxed_mesh_handshakes_total", "result" => "rejected").increment(1);
            let _ = send_reject(
                &mut writer,
                "expected hello frame",
                ctx.config.max_frame_bytes,
            )
            .await;
            writer.close().await;
            return Err(MeshError::Protocol {
                message: "first mesh frame must be Hello".to_owned(),
            });
        }
    };

    let verify_keys = ctx.config.verify_keys();
    if let Err(err) = verify_hello(&peer_hello, &verify_keys, &ctx.config.allow_peers) {
        metrics::counter!("kxed_mesh_handshakes_total", "result" => "rejected").increment(1);
        let _ = send_reject(&mut writer, &err.to_string(), ctx.config.max_frame_bytes).await;
        writer.close().await;
        return Err(err);
    }
    metrics::counter!("kxed_mesh_handshakes_total", "result" => "ok").increment(1);

    let queue_capacity = ctx.config.max_in_flight.saturating_mul(4).max(256);
    let (frame_tx, frame_rx) = mpsc::channel(queue_capacity);
    let initial_id = match direction {
        MeshDirection::Outbound => 1,
        MeshDirection::Inbound => 2,
    };
    let session = PeerSession {
        shared: Arc::new(SessionShared {
            session_id: ctx.registry.next_session_id(),
            peer_slug: peer_hello.app_slug,
            instance_id: peer_hello.instance_id,
            direction,
            max_frame_bytes: ctx.config.max_frame_bytes,
            max_in_flight: ctx.config.max_in_flight,
            stream_initial_credits: ctx.config.stream_initial_credits,
            next_stream_id: AtomicU64::new(initial_id),
            peer_draining: AtomicBool::new(false),
            in_flight: AtomicUsize::new(0),
            frame_tx,
            pending_calls: Mutex::new(HashMap::new()),
            pending_acks: Mutex::new(HashMap::new()),
            streams: Mutex::new(HashMap::new()),
            inbound_tasks: Mutex::new(HashMap::new()),
            closed: CancellationToken::new(),
            global_in_flight: ctx.registry.global_in_flight(),
            drain_notify: ctx.registry.drain_notify(),
        }),
    };

    ctx.registry.register(session.clone());
    metrics::gauge!(
        "kxed_mesh_connections",
        "direction" => direction.as_label()
    )
    .increment(1.0);
    if ctx.registry.is_local_draining() {
        session.send_drain();
    }

    let writer_max = ctx.config.max_frame_bytes;
    let writer_closed = session.shared.closed.clone();
    let writer_handle = tokio::spawn(drive_writer(writer, frame_rx, writer_max, writer_closed));

    let result = drive_reader(reader, &session, &ctx).await;

    session.shared.closed.cancel();
    ctx.registry.unregister(session.session_id());
    cleanup_session(&session);
    writer_handle.abort();
    metrics::gauge!(
        "kxed_mesh_connections",
        "direction" => direction.as_label()
    )
    .decrement(1.0);
    result
}

async fn drive_writer(
    mut writer: TransportWriter,
    mut frame_rx: mpsc::Receiver<MeshFrame>,
    max_frame_bytes: usize,
    closed: CancellationToken,
) {
    loop {
        tokio::select! {
            biased;
            () = closed.cancelled() => {
                while let Ok(frame) = frame_rx.try_recv() {
                    if let Ok(bytes) = encode_frame(&frame, max_frame_bytes) {
                        let _ = writer.send_binary(bytes).await;
                    }
                }
                writer.close().await;
                return;
            }
            maybe_frame = frame_rx.recv() => {
                let Some(frame) = maybe_frame else {
                    writer.close().await;
                    return;
                };
                match encode_frame(&frame, max_frame_bytes) {
                    Ok(bytes) => {
                        if writer.send_binary(bytes).await.is_err() {
                            closed.cancel();
                            return;
                        }
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "dropping oversized outbound mesh frame");
                    }
                }
            }
        }
    }
}

async fn drive_reader(
    mut reader: TransportReader,
    session: &PeerSession,
    ctx: &SessionContext,
) -> Result<(), MeshError> {
    let heartbeat = ctx.config.heartbeat_interval;
    let idle_limit = heartbeat.saturating_mul(3);
    let mut ticker = tokio::time::interval(heartbeat);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ticker.tick().await;
    let mut last_rx = Instant::now();
    let mut ping_seq = 0u64;

    loop {
        tokio::select! {
            () = ctx.stop.cancelled() => return Ok(()),
            () = session.shared.closed.cancelled() => return Ok(()),
            _ = ticker.tick() => {
                if last_rx.elapsed() > idle_limit {
                    return Err(MeshError::ConnectionLost {
                        peer: session.peer_slug().to_owned(),
                        reason: "heartbeat timeout".to_owned(),
                    });
                }
                ping_seq = ping_seq.wrapping_add(1);
                let _ = session.shared.frame_tx.try_send(MeshFrame::Ping { seq: ping_seq });
            }
            recv = reader.recv_binary() => {
                match recv? {
                    Some(bytes) => {
                        last_rx = Instant::now();
                        let frame = decode_frame(&bytes, session.shared.max_frame_bytes)?;
                        inbound::dispatch_frame(session, ctx, frame);
                    }
                    None => return Ok(()),
                }
            }
        }
    }
}

async fn send_reject(writer: &mut TransportWriter, reason: &str, max_frame_bytes: usize) {
    let frame = MeshFrame::HelloReject {
        reason: reason.to_owned(),
    };
    if let Ok(bytes) = encode_frame(&frame, max_frame_bytes) {
        let _ = writer.send_binary(bytes).await;
    }
}

fn cleanup_session(session: &PeerSession) {
    let lost = RemoteError {
        code: "mesh_connection_lost".to_owned(),
        status: 503,
        message: "mesh session disconnected".to_owned(),
        not_executed: false,
    };
    for (_, tx) in session.shared.pending_calls.lock().drain() {
        let _ = tx.send(Err(lost.clone()));
    }
    for (_, tx) in session.shared.pending_acks.lock().drain() {
        let _ = tx.send(Some(lost.clone()));
    }
    for (_, entry) in session.shared.streams.lock().drain() {
        entry.cancel.cancel();
        let _ = entry.inbound_tx.try_send(StreamEvent::Cancelled);
    }
    for (_, token) in session.shared.inbound_tasks.lock().drain() {
        token.cancel();
    }
}
