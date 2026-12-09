//! 集群一致键摘要的发布与比对。摘要不同的对端照常入网，只计数并写 warn：拒绝入网会让一次配置滚动把集群切成两半。

use crate::fabric::handle::{FabricHandle, Inner, MembershipProjection};
use crate::fabric::metrics::WARN_INTERVAL;
use kxed_utils::log_gate::WindowState;
use parking_lot::Mutex;
use std::sync::atomic::Ordering;
use std::sync::OnceLock;
use std::time::Instant;

#[derive(Default)]
pub(in crate::fabric::handle) struct ClusterConsistent {
    digest: OnceLock<u64>,
    warnings: Mutex<WindowState>,
}

impl FabricHandle {
    /// 发布本进程集群一致键的摘要（[`crate::fabric::cluster_consistent_digest`]），只取第一次的值；
    /// 发布之前本机不经 gossip 发出摘要，也不与对端比对。
    #[doc(hidden)]
    pub fn publish_cluster_consistent(&self, digest: u64) {
        let _ = self.inner.cluster_consistent.digest.set(digest);
    }

    pub(in crate::fabric::handle) fn cluster_consistent(&self) -> Option<u64> {
        self.inner.cluster_consistent.digest.get().copied()
    }
}

/// 每次成员刷新按摘要不同的对端各计一次，不一致持续期间计数持续上涨；对端未发布摘要时不比。
pub(in crate::fabric::handle) fn compare(inner: &Inner, members: &MembershipProjection) {
    let Some(local) = inner.cluster_consistent.digest.get().copied() else {
        return;
    };
    let mut mismatched: Vec<String> = members
        .values()
        .filter(|peer| {
            peer.cluster_consistent
                .is_some_and(|digest| digest != local)
        })
        .map(|peer| peer.id.to_string())
        .collect();
    if mismatched.is_empty() {
        return;
    }
    inner
        .metrics
        .cluster_consistent_mismatch
        .fetch_add(mismatched.len() as u64, Ordering::Relaxed);
    let permit = inner
        .cluster_consistent
        .warnings
        .lock()
        .admit(WARN_INTERVAL, Instant::now());
    if let Some(suppressed) = permit {
        mismatched.sort();
        tracing::warn!(
            peers = %mismatched.join(","),
            suppressed,
            "Fabric peers run with different cluster-consistent configuration; compare the cluster_consistent lines of `config check` on every host"
        );
    }
}
