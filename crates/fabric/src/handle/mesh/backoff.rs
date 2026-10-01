use super::MESH_TICK;
use crate::membership::LivePeer;
use crate::session::hello_version_mismatch;
use crate::types::{NodeCapabilities, NodeId};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// 持续失败的对端最多每 5 秒重拨一次：既不每 tick 刷日志和计数，也不让恢复后的重连等太久。
pub(in crate::handle) const DIAL_BACKOFF_CEILING: Duration = Duration::from_secs(5);
/// 同一类 warn 每 30 秒至多一条，其余降为 debug 并计入下一条的 `suppressed`。
pub(in crate::handle) const WARN_INTERVAL: Duration = Duration::from_secs(30);

/// 只有不会随重拨自愈、需要运维介入的握手失败才写 warn。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::handle) enum WarnCause {
    Auth,
    Version,
}

impl WarnCause {
    pub(in crate::handle) fn of(error: &std::io::Error) -> Option<Self> {
        if hello_version_mismatch(error).is_some() {
            Some(Self::Version)
        } else if error.kind() == std::io::ErrorKind::PermissionDenied {
            Some(Self::Auth)
        } else {
            None
        }
    }
}

#[derive(Default)]
pub(in crate::handle) struct WarnWindow {
    warned_at: Option<Instant>,
    suppressed: u64,
}

impl WarnWindow {
    /// `Some(suppressed)` 表示这一条写 warn，并带上自上一条以来被降级的条数。
    pub(in crate::handle) fn permit(&mut self, now: Instant, force: bool) -> Option<u64> {
        let quiet = self
            .warned_at
            .is_some_and(|at| now.saturating_duration_since(at) < WARN_INTERVAL);
        if quiet && !force {
            self.suppressed += 1;
            return None;
        }
        self.warned_at = Some(now);
        Some(std::mem::take(&mut self.suppressed))
    }
}

struct PeerDial {
    generation: u64,
    capabilities: NodeCapabilities,
    failures: u32,
    retry_at: Instant,
    cause: Option<WarnCause>,
    warnings: WarnWindow,
}

impl PeerDial {
    fn fresh(peer: &LivePeer, now: Instant) -> Self {
        Self {
            generation: peer.generation,
            capabilities: peer.capabilities,
            failures: 0,
            retry_at: now,
            cause: None,
            warnings: WarnWindow::default(),
        }
    }

    fn same_identity(&self, peer: &LivePeer) -> bool {
        self.generation == peer.generation && self.capabilities == peer.capabilities
    }
}

/// 按 (NodeId, generation, capabilities) 记录连续 dial 失败。首次失败仍在下一个 tick 重拨，
/// 之后间隔从 200ms 翻倍到 5 秒；session 装上、换代或 capability 变化时清零。
#[derive(Default)]
pub(in crate::handle) struct DialBackoff {
    peers: Mutex<HashMap<NodeId, PeerDial>>,
}

impl DialBackoff {
    pub(in crate::handle) fn due(&self, peer: &LivePeer, now: Instant) -> bool {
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
    pub(in crate::handle) fn failed(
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
        cause.and_then(|_| state.warnings.permit(now, changed))
    }

    pub(in crate::handle) fn clear(&self, peer: NodeId) {
        self.peers.lock().remove(&peer);
    }

    pub(in crate::handle) fn retain(&self, keep: impl Fn(&NodeId) -> bool) {
        self.peers.lock().retain(|node, _| keep(node));
    }
}

pub(in crate::handle) fn retry_delay(failures: u32) -> Duration {
    if failures <= 1 {
        return Duration::ZERO;
    }
    let doublings = (failures - 1).min(6);
    MESH_TICK
        .saturating_mul(1 << doublings)
        .min(DIAL_BACKOFF_CEILING)
}

/// 入站握手失败没有可信的对端身份（地址端口每次都变），按原因全进程共用一个 30 秒窗口；
/// 不带退避的旧版本对端每 100ms 重拨一次，也只留下有界的 warn。
#[derive(Default)]
pub(in crate::handle) struct InboundWarnings {
    auth: Mutex<WarnWindow>,
    version: Mutex<WarnWindow>,
}

impl InboundWarnings {
    pub(in crate::handle) fn permit(&self, cause: WarnCause, now: Instant) -> Option<u64> {
        let window = match cause {
            WarnCause::Auth => &self.auth,
            WarnCause::Version => &self.version,
        };
        window.lock().permit(now, false)
    }
}
