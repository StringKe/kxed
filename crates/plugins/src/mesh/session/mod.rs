mod dialer;
mod handshake;
mod inbound;
mod outbound;

pub(crate) use dialer::spawn_peer_dialers;
#[cfg(test)]
pub(crate) use inbound::dispatch_frame;

use crate::mesh::codec::{FrameDecoder, FrameEncoder};
use crate::mesh::config::{MeshConfig, MeshE2eMode};
use crate::mesh::error::{MeshError, RemoteError};
use crate::mesh::handlers::MeshHandlers;
use crate::mesh::protocol::{HelloRejectCode, MeshFrame};
use crate::mesh::registry::{MeshRegistry, RegisterAttempt};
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

type PendingCallTx = oneshot::Sender<Result<Vec<u8>, RemoteError>>;
type PendingAckTx = oneshot::Sender<Option<RemoteError>>;

/// 即时探活 `Ping`/`Pong` 序列号高位标记，与常规心跳序列号严格隔离。
pub(crate) const PROBE_PING_BIT: u64 = 1 << 63;

const MAX_CONFLICT_PROBE_TIMEOUT: Duration = Duration::from_millis(1_500);
const MAX_CONFLICT_PROBE_ATTEMPTS: usize = 4;

static NEXT_PROBE_SEQ: AtomicU64 = AtomicU64::new(1);

/// 运行单条对等会话所需的本地上下文与配置。
pub(crate) struct SessionContext {
    pub(crate) local_slug: String,
    pub(crate) local_instance_id: String,
    pub(crate) local_boot_id: [u8; 16],
    pub(crate) dial_slot: Option<u32>,
    pub(crate) conn_epoch: u64,
    pub(crate) expected_peer_slug: Option<String>,
    pub(crate) effective_e2e_mode: MeshE2eMode,
    pub(crate) peer_drain_notify: Option<Arc<Notify>>,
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
    pub(crate) boot_id: [u8; 16],
    pub(crate) dial_slot: Option<u32>,
    pub(crate) conn_epoch: u64,
    pub(crate) direction: MeshDirection,
    pub(crate) max_frame_bytes: usize,
    pub(crate) max_in_flight: usize,
    pub(crate) stream_initial_credits: u32,
    pub(crate) next_stream_id: AtomicU64,
    pub(crate) peer_draining: AtomicBool,
    pub(crate) peer_drain_notify: Option<Arc<Notify>>,
    pub(crate) in_flight: AtomicUsize,
    pub(crate) ewma_rtt_us: AtomicU64,
    pub(crate) pending_ping: Mutex<Option<(u64, Instant)>>,
    pub(crate) probe_waiters: Mutex<HashMap<u64, oneshot::Sender<()>>>,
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

    pub(crate) fn boot_id(&self) -> [u8; 16] {
        self.shared.boot_id
    }

    pub(crate) fn dial_slot(&self) -> Option<u32> {
        self.shared.dial_slot
    }

    pub(crate) fn conn_epoch(&self) -> u64 {
        self.shared.conn_epoch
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

    pub(crate) fn ewma_rtt_us(&self) -> u64 {
        self.shared.ewma_rtt_us.load(Ordering::Acquire)
    }

    pub(crate) fn rtt_ms(&self) -> Option<u64> {
        let us = self.ewma_rtt_us();
        (us > 0).then_some(us / 1000)
    }

    /// 唤醒与即时探活 `Ping` 匹配的等待者。
    pub(crate) fn complete_probe(&self, seq: u64) {
        if let Some(tx) = self.shared.probe_waiters.lock().remove(&seq) {
            let _ = tx.send(());
        }
    }

    /// 锁外即时探活：发送带 `PROBE_PING_BIT` 的 `Ping` 并等待 `Pong`；写通道满、会话关闭或超时立即返回 `false`。
    pub(crate) async fn probe_alive(&self, timeout: Duration) -> bool {
        if self.shared.closed.is_cancelled() || timeout.is_zero() {
            return false;
        }
        let seq =
            (NEXT_PROBE_SEQ.fetch_add(1, Ordering::Relaxed) & !PROBE_PING_BIT) | PROBE_PING_BIT;
        let (tx, rx) = oneshot::channel();
        self.shared.probe_waiters.lock().insert(seq, tx);

        struct ProbeCleanup<'a> {
            shared: &'a SessionShared,
            seq: u64,
        }

        impl Drop for ProbeCleanup<'_> {
            fn drop(&mut self) {
                self.shared.probe_waiters.lock().remove(&self.seq);
            }
        }

        let _cleanup = ProbeCleanup {
            shared: &self.shared,
            seq,
        };

        if self
            .shared
            .frame_tx
            .try_send(MeshFrame::Ping { seq })
            .is_err()
        {
            return false;
        }

        tokio::select! {
            res = rx => res.is_ok(),
            () = self.shared.closed.cancelled() => false,
            () = tokio::time::sleep(timeout) => false,
        }
    }

    /// 收到对端 `Pong` 后按 EWMA（α = 1/4）更新连接 RTT 并记录观测直方图。
    pub(crate) fn record_pong(&self, seq: u64) {
        let sent_at = {
            let mut guard = self.shared.pending_ping.lock();
            match *guard {
                Some((pending_seq, ts)) if pending_seq == seq => {
                    *guard = None;
                    Some(ts)
                }
                _ => None,
            }
        };
        if let Some(ts) = sent_at {
            let elapsed = ts.elapsed();
            let sample_us = elapsed.as_micros().clamp(1, u64::MAX as u128) as u64;
            let prev = self.shared.ewma_rtt_us.load(Ordering::Acquire);
            let next = if prev == 0 {
                sample_us
            } else {
                ((prev.saturating_mul(3)).saturating_add(sample_us) / 4).max(1)
            };
            self.shared.ewma_rtt_us.store(next, Ordering::Release);
            metrics::histogram!(
                "kxed_mesh_rtt_seconds",
                "peer" => self.shared.peer_slug.clone()
            )
            .record(elapsed.as_secs_f64());
        }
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

/// 在已建立的底层 WebSocket 上执行双向 Hello 握手、多副本冲突仲裁并驱动对称多路复用会话直到断开。
pub(crate) async fn run_session(
    mut reader: TransportReader,
    mut writer: TransportWriter,
    direction: MeshDirection,
    ctx: SessionContext,
) -> Result<(), MeshError> {
    let mut outcome =
        handshake::perform_handshake(&mut reader, &mut writer, direction, &ctx).await?;

    let queue_capacity = ctx.config.max_in_flight.saturating_mul(4).max(256);
    let (frame_tx, frame_rx) = mpsc::channel(queue_capacity);
    let initial_id = match direction {
        MeshDirection::Outbound => 1,
        MeshDirection::Inbound => 2,
    };
    let session = PeerSession {
        shared: Arc::new(SessionShared {
            session_id: ctx.registry.next_session_id(),
            peer_slug: outcome.peer_slug,
            instance_id: outcome.instance_id,
            boot_id: outcome.boot_id,
            dial_slot: outcome.dial_slot,
            conn_epoch: outcome.conn_epoch,
            direction,
            max_frame_bytes: ctx.config.max_frame_bytes,
            max_in_flight: ctx.config.max_in_flight,
            stream_initial_credits: ctx.config.stream_initial_credits,
            next_stream_id: AtomicU64::new(initial_id),
            peer_draining: AtomicBool::new(false),
            peer_drain_notify: ctx.peer_drain_notify.clone(),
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
            global_in_flight: ctx.registry.global_in_flight(),
            drain_notify: ctx.registry.drain_notify(),
        }),
    };

    let probe_timeout = (ctx.config.handshake_timeout / 2)
        .min(MAX_CONFLICT_PROBE_TIMEOUT)
        .max(Duration::from_millis(1));
    let mut probe_attempts = 0usize;
    let evicted = loop {
        match ctx.registry.try_register(
            session.clone(),
            &ctx.local_slug,
            &ctx.local_instance_id,
            ctx.local_boot_id,
        ) {
            RegisterAttempt::Registered { evicted } => break evicted,
            RegisterAttempt::StaleEpoch { existing_epoch } => {
                let reason = format!(
                    "stale connection epoch {} (active epoch {})",
                    session.conn_epoch(),
                    existing_epoch
                );
                handshake::reject_post_handshake(
                    &mut writer,
                    &mut outcome.encoder,
                    HelloRejectCode::StaleEpoch,
                    "stale_epoch",
                    &reason,
                )
                .await;
                return Err(MeshError::AuthFailed { reason });
            }
            RegisterAttempt::DuplicateDirection => {
                let peer = session.peer_slug().to_owned();
                let reason = format!(
                    "duplicate connection direction detected for `{peer}`/`{}`",
                    session.instance_id()
                );
                tracing::warn!(
                    target: "kxed::mesh",
                    peer = %peer,
                    instance_id = %session.instance_id(),
                    direction = direction.as_label(),
                    "mutual dialing detected; suppressing redundant direction (remove one side's [peers.*] entry)"
                );
                handshake::reject_post_handshake(
                    &mut writer,
                    &mut outcome.encoder,
                    HelloRejectCode::DuplicateDirection,
                    "duplicate_direction",
                    &reason,
                )
                .await;
                return Err(MeshError::DuplicateDirection { peer });
            }
            RegisterAttempt::NeedProbe {
                conflicting_boot_id,
                representative,
            } => {
                probe_attempts += 1;
                let conflict_alive = probe_attempts > MAX_CONFLICT_PROBE_ATTEMPTS
                    || representative.probe_alive(probe_timeout).await;
                if conflict_alive {
                    let peer = session.peer_slug().to_owned();
                    let instance_id = session.instance_id().to_owned();
                    let reason = format!(
                        "instance_id `{instance_id}` is already active with a different boot_id"
                    );
                    tracing::error!(
                        target: "kxed::mesh",
                        peer = %peer,
                        instance_id = %instance_id,
                        existing_boot_id = ?conflicting_boot_id,
                        incoming_boot_id = ?session.boot_id(),
                        "rejected mesh session due to active instance_id conflict"
                    );
                    handshake::reject_post_handshake(
                        &mut writer,
                        &mut outcome.encoder,
                        HelloRejectCode::InstanceIdConflict,
                        "instance_conflict",
                        &reason,
                    )
                    .await;
                    return Err(MeshError::InstanceIdConflict { peer, instance_id });
                }
                let dead_sessions = ctx.registry.evict_boot(
                    session.peer_slug(),
                    session.instance_id(),
                    conflicting_boot_id,
                );
                for old in dead_sessions {
                    old.close();
                }
            }
        }
    };
    for old in evicted {
        old.close();
    }

    metrics::counter!("kxed_mesh_handshakes_total", "result" => "ok").increment(1);
    metrics::gauge!("kxed_mesh_connections", "direction" => direction.as_label()).increment(1.0);
    if ctx.registry.is_local_draining() {
        session.send_drain();
    }

    let writer_closed = session.shared.closed.clone();
    let mut writer_handle = tokio::spawn(drive_writer(
        writer,
        frame_rx,
        outcome.encoder,
        writer_closed,
    ));

    let result = drive_reader(reader, outcome.decoder, &session, &ctx).await;

    session.shared.closed.cancel();
    ctx.registry.unregister(session.session_id());
    cleanup_session(&session);
    const WRITER_DRAIN_GRACE: std::time::Duration = std::time::Duration::from_secs(1);
    if tokio::time::timeout(WRITER_DRAIN_GRACE, &mut writer_handle)
        .await
        .is_err()
    {
        writer_handle.abort();
    }
    metrics::gauge!("kxed_mesh_connections", "direction" => direction.as_label()).decrement(1.0);
    result
}

async fn drive_writer(
    mut writer: TransportWriter,
    mut frame_rx: mpsc::Receiver<MeshFrame>,
    mut encoder: FrameEncoder,
    closed: CancellationToken,
) {
    loop {
        tokio::select! {
            biased;
            () = closed.cancelled() => {
                while let Ok(frame) = frame_rx.try_recv() {
                    if let Ok(bytes) = encoder.encode(&frame) {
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
                match encoder.encode(&frame) {
                    Ok(bytes) => {
                        if writer.send_binary(bytes).await.is_err() {
                            closed.cancel();
                            return;
                        }
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "dropping oversized or unencodable outbound mesh frame");
                    }
                }
            }
        }
    }
}

async fn drive_reader(
    mut reader: TransportReader,
    mut decoder: FrameDecoder,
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
                ping_seq = ping_seq.wrapping_add(1) & !PROBE_PING_BIT;
                *session.shared.pending_ping.lock() = Some((ping_seq, Instant::now()));
                let _ = session.shared.frame_tx.try_send(MeshFrame::Ping { seq: ping_seq });
            }
            recv = reader.recv_binary() => {
                match recv? {
                    Some(bytes) => {
                        last_rx = Instant::now();
                        let frame = decoder.decode(&bytes)?;
                        if let MeshFrame::HelloReject { code, reason } = frame {
                            metrics::counter!(
                                "kxed_mesh_handshakes_total",
                                "result" => handshake::reject_metric_label(code)
                            )
                            .increment(1);
                            return Err(handshake::map_hello_reject(
                                code,
                                reason,
                                session.peer_slug(),
                                &ctx.local_instance_id,
                            ));
                        }
                        inbound::dispatch_frame(session, ctx, frame);
                    }
                    None => return Ok(()),
                }
            }
        }
    }
}

fn cleanup_session(session: &PeerSession) {
    let lost = RemoteError {
        code: "mesh_connection_lost".to_owned(),
        status: 503,
        message: "mesh session disconnected".to_owned(),
        not_executed: false,
    };
    session.shared.probe_waiters.lock().clear();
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
