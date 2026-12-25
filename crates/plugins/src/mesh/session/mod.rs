mod dialer;
mod driver;
mod handshake;
mod inbound;
mod outbound;

pub(crate) use dialer::spawn_peer_dialers;
#[cfg(test)]
pub(crate) use dialer::wait_duplicate_direction;
pub(crate) use driver::run_session;
#[cfg(test)]
pub(crate) use inbound::dispatch_frame;

use crate::mesh::config::{MeshConfig, MeshE2eMode};
use crate::mesh::error::RemoteError;
use crate::mesh::handlers::MeshHandlers;
use crate::mesh::protocol::MeshFrame;
use crate::mesh::registry::MeshRegistry;
use crate::mesh::stream::StreamEntry;
use crate::mesh::types::MeshDirection;
use kxed_core::AppCtx;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

type PendingCallTx = oneshot::Sender<Result<Vec<u8>, RemoteError>>;
type PendingAckTx = oneshot::Sender<Option<RemoteError>>;

/// 即时探活 `Ping`/`Pong` 序列号高位标记，与常规心跳序列号严格隔离。
pub(crate) const PROBE_PING_BIT: u64 = 1 << 63;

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
