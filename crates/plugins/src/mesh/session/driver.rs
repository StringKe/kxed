use super::{handshake, inbound, PeerSession, SessionContext, SessionShared, PROBE_PING_BIT};
use crate::mesh::codec::{FrameDecoder, FrameEncoder};
use crate::mesh::error::{MeshError, RemoteError};
use crate::mesh::protocol::{HelloRejectCode, MeshFrame};
use crate::mesh::registry::RegisterAttempt;
use crate::mesh::stream::StreamEvent;
use crate::mesh::transport::{TransportReader, TransportWriter};
use crate::mesh::types::MeshDirection;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const MAX_CONFLICT_PROBE_TIMEOUT: Duration = Duration::from_millis(1_500);
const MAX_CONFLICT_PROBE_ATTEMPTS: usize = 4;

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
                let peer = String::from(session.peer_slug());
                let instance_id = String::from(session.instance_id());
                let reason =
                    format!("duplicate connection direction detected for `{peer}`/`{instance_id}`");
                ctx.registry.report_mutual_dialing(
                    &peer,
                    &instance_id,
                    outcome.capabilities,
                    direction,
                );
                handshake::reject_post_handshake(
                    &mut writer,
                    &mut outcome.encoder,
                    HelloRejectCode::DuplicateDirection,
                    "duplicate_direction",
                    &reason,
                )
                .await;
                return Err(MeshError::DuplicateDirection { peer, instance_id });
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

    let result = drive_reader(
        reader,
        outcome.decoder,
        outcome.capabilities,
        &session,
        &ctx,
    )
    .await;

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
    peer_capabilities: u64,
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
                            if code == HelloRejectCode::DuplicateDirection {
                                ctx.registry.report_mutual_dialing(
                                    session.peer_slug(),
                                    session.instance_id(),
                                    peer_capabilities,
                                    session.direction(),
                                );
                            }
                            return Err(handshake::map_hello_reject(
                                code,
                                reason,
                                session.peer_slug(),
                                session.instance_id(),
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
