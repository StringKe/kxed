use super::MESH_TICK;
use crate::fabric::membership::LivePeer;
use crate::fabric::metrics::WARN_INTERVAL;
use kxed_utils::log_gate::WindowState;
use crate::fabric::session::hello_version_mismatch;
use crate::fabric::types::{NodeId, ProcessCapabilities};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// 持续失败的对端最多每 5 秒重拨一次：既不每 tick 刷日志和计数，也不让恢复后的重连等太久。
pub(in crate::fabric::handle) const DIAL_BACKOFF_CEILING: Duration = Duration::from_secs(5);
pub(in crate::fabric::handle) const ADMISSION_RETRY: Duration = MESH_TICK;

/// 只有不会随重拨自愈、需要运维介入的握手失败才写 warn。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::fabric::handle) enum WarnCause {
    Auth,
    Version,
}

impl WarnCause {
    pub(in crate::fabric::handle) fn of(error: &std::io::Error) -> Option<Self> {
        if hello_version_mismatch(error).is_some() {
            Some(Self::Version)
        } else if error.kind() == std::io::ErrorKind::PermissionDenied {
            Some(Self::Auth)
        } else {
            None
        }
    }
}

struct PeerDial {
    generation: u64,
    capabilities: ProcessCapabilities,
    failures: u32,
    retry_at: Instant,
    cause: Option<WarnCause>,
    warnings: WindowState,
}

impl PeerDial {
    fn fresh(peer: &LivePeer, now: Instant) -> Self {
        Self {
            generation: peer.generation,
            capabilities: peer.capabilities,
            failures: 0,
            retry_at: now,
            cause: None,
            warnings: WindowState::default(),
        }
    }

    fn same_identity(&self, peer: &LivePeer) -> bool {
        self.generation == peer.generation && self.capabilities == peer.capabilities
    }
}

/// 按 (NodeId, generation, capabilities) 记录连续 dial 失败。首次失败仍在下一个 tick 重拨，之后间隔从 200ms 翻倍到 5 秒；session 装上、换代或 capability 变化时清零。
#[derive(Default)]
pub(in crate::fabric::handle) struct DialBackoff {
    peers: Mutex<HashMap<NodeId, PeerDial>>,
}

impl DialBackoff {
    pub(in crate::fabric::handle) fn due(&self, peer: &LivePeer, now: Instant) -> bool {
        let mut peers = self.peers.lock();
        match peers.get(&peer.id) {
            None => true,
            Some(state) if !state.same_identity(peer) => {
                peers.remove(&peer.id);
                true
            }
            Some(state) => now >= state.retry_at,
        }
    }

    /// 记一次失败并返回这条失败该写 warn（`Some(suppressed)`）还是 debug。
    pub(in crate::fabric::handle) fn failed(
        &self,
        peer: &LivePeer,
        cause: Option<WarnCause>,
        now: Instant,
    ) -> Option<u64> {
        let mut peers = self.peers.lock();
        let state = peers
            .entry(peer.id)
            .or_insert_with(|| PeerDial::fresh(peer, now));
        if !state.same_identity(peer) {
            *state = PeerDial::fresh(peer, now);
        }
        state.failures = state.failures.saturating_add(1);
        state.retry_at = now + retry_delay(state.failures);
        let changed = state.cause != cause;
        state.cause = cause;
        cause.and_then(|_| state.warnings.admit_forced(WARN_INTERVAL, now, changed))
    }

    /// 接纳被拒只说明某一侧的成员视图还没收敛，下一个 tick 就可能成立：重拨间隔封顶 `ADMISSION_RETRY`，不按连续失败翻倍，否则 gossip 收敛后 session 还要多等数百毫秒。
    pub(in crate::fabric::handle) fn refused(&self, peer: &LivePeer, now: Instant) {
        let mut peers = self.peers.lock();
        let state = peers
            .entry(peer.id)
            .or_insert_with(|| PeerDial::fresh(peer, now));
        if !state.same_identity(peer) {
            *state = PeerDial::fresh(peer, now);
        }
        state.failures = state.failures.saturating_add(1);
        state.retry_at = now + retry_delay(state.failures).min(ADMISSION_RETRY);
    }

    pub(in crate::fabric::handle) fn clear(&self, peer: NodeId) {
        self.peers.lock().remove(&peer);
    }

    pub(in crate::fabric::handle) fn retain(&self, keep: impl Fn(&NodeId) -> bool) {
        self.peers.lock().retain(|node, _| keep(node));
    }
}

pub(in crate::fabric::handle) fn retry_delay(failures: u32) -> Duration {
    if failures <= 1 {
        return Duration::ZERO;
    }
    let doublings = (failures - 1).min(6);
    MESH_TICK
        .saturating_mul(1 << doublings)
        .min(DIAL_BACKOFF_CEILING)
}

/// 入站握手失败时尚无可信对端身份（源端口每次变化），按原因全进程共用 30 秒限频窗口，即使对端高频重拨也只产生有界 warn。
#[derive(Default)]
pub(in crate::fabric::handle) struct InboundWarnings {
    auth: Mutex<WindowState>,
    version: Mutex<WindowState>,
}

impl InboundWarnings {
    pub(in crate::fabric::handle) fn permit(&self, cause: WarnCause, now: Instant) -> Option<u64> {
        let window = match cause {
            WarnCause::Auth => &self.auth,
            WarnCause::Version => &self.version,
        };
        window.lock().admit(WARN_INTERVAL, now)
    }
}
