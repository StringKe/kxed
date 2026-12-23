//! 双向互拨的判定与告警：分清「两端的 worker 各自要用这份 peers」和「有一端的 peers 条目是多余的」。

use super::MeshRegistry;
use crate::mesh::protocol::CAP_WORKERS_DIAL;
use crate::mesh::types::MeshDirection;
use kxed_utils::log_gate::KeyedLogWindow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// 多余的互拨在重启之前不会自己消失，每个对端应用每小时提醒一次。
const WARN_WINDOW: Duration = Duration::from_secs(60 * 60);

pub(crate) struct MutualDialing {
    workers_dial: AtomicBool,
    warnings: KeyedLogWindow<Box<str>>,
}

impl MutualDialing {
    pub(super) fn new() -> Self {
        Self {
            workers_dial: AtomicBool::new(false),
            warnings: KeyedLogWindow::new(WARN_WINDOW),
        }
    }
}

impl MeshRegistry {
    /// 本实例是 web 角色，而同应用的 worker 不监听、按同一份 `peers` 自己拨出：删掉 `peers` 会让 worker 连不上对端。
    pub(crate) fn set_workers_dial(&self, workers_dial: bool) {
        self.mutual
            .workers_dial
            .store(workers_dial, Ordering::Release);
    }

    /// 写进本端 Hello 的能力位，对端据此判断互拨是否多余。
    pub(crate) fn role_capabilities(&self) -> u64 {
        if self.mutual.workers_dial.load(Ordering::Acquire) {
            CAP_WORKERS_DIAL
        } else {
            0
        }
    }

    /// 记录一次因互拨而让步的连接。两端的 worker 都要靠自己的 `peers` 拨出时，没有哪一端的条目可删，只记 debug；
    /// 其余情况至少有一端的条目是多余的，告警。
    pub(crate) fn report_mutual_dialing(
        &self,
        peer: &str,
        instance_id: &str,
        peer_capabilities: u64,
        direction: MeshDirection,
    ) {
        if self.role_capabilities() & peer_capabilities & CAP_WORKERS_DIAL != 0 {
            tracing::debug!(
                target: "kxed::mesh",
                peer,
                instance_id,
                direction = direction.as_label(),
                "both applications dial each other for their workers; keeping one direction"
            );
            return;
        }
        if let Some(suppressed) = self.mutual.warnings.admit_str(peer, Instant::now()) {
            tracing::warn!(
                target: "kxed::mesh",
                peer,
                instance_id,
                direction = direction.as_label(),
                suppressed,
                "mutual dialing detected; suppressing redundant direction (remove one side's [peers.*] entry)"
            );
        }
    }
}
