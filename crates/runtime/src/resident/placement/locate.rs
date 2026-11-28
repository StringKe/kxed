//! 放置判定结果与准入复核。

use super::PlacementState;
use crate::fabric::NodeId;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::time::Instant;

/// 单次放置判定的结果：在同一次视图快照读取中同时确定本机是否持有归属以及远端目标节点。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Locate {
    /// 本机持有归属，附带判定时的视图 epoch 供新建 slot 预置 `verified_epoch`。
    Local(u64),
    /// 当前视图判定归属位于其他节点；由调用方决定发起远端调用或拒绝请求。
    Foreign(NodeId),
    LeaseExpired,
    Degraded,
    /// 进程启动后尚未完成首次租约刷新（`!primed`），调用方应等待 [`PlacementState::wait_primed`]。
    Bootstrapping,
}

impl PlacementState {
    /// 冷激活准入判定：尚无本地 slot，直接按当前视图计算 HRW 归属。
    pub(crate) fn locate_new(&self, digest: &[u8; 16], now: Instant) -> Locate {
        if !self.clustering_enabled {
            return Locate::Local(0);
        }
        if !self.lease.valid(now) {
            if !self.primed.load(Ordering::Acquire) {
                return Locate::Bootstrapping;
            }
            self.metrics.record_lease_expire();
            return Locate::LeaseExpired;
        }
        let view = self.view();
        if view.is_degraded() {
            return Locate::Degraded;
        }
        view.locate(digest)
    }

    /// 已存在 slot 的准入判定：优先匹配 `verified_epoch` 原子缓存，未命中且视图健康时重算 HRW 并回写。
    pub(crate) fn locate_existing(
        &self,
        digest: &[u8; 16],
        verified_epoch: &AtomicU64,
        now: Instant,
    ) -> Locate {
        if !self.clustering_enabled {
            return Locate::Local(0);
        }
        if !self.lease.valid(now) {
            if !self.primed.load(Ordering::Acquire) {
                return Locate::Bootstrapping;
            }
            self.metrics.record_lease_expire();
            return Locate::LeaseExpired;
        }
        let epoch = self.view_epoch.load(Ordering::Acquire);
        if verified_epoch.load(Ordering::Acquire) == epoch {
            return Locate::Local(epoch);
        }
        let view = self.view();
        if view.is_degraded() {
            return Locate::Degraded;
        }
        let outcome = view.locate(digest);
        if let Locate::Local(epoch) = outcome {
            verified_epoch.store(epoch, Ordering::Release);
        }
        outcome
    }

    /// 冷激活落表前的分片写锁内复核：校验租约有效性、租约代次与视图 epoch 均未变化，且不重复计入 `lease_expire_total`。
    pub(crate) fn still_owner(
        &self,
        digest: &[u8; 16],
        epoch: u64,
        generation: u64,
        now: Instant,
    ) -> bool {
        if !self.clustering_enabled {
            return true;
        }
        self.lease.valid(now)
            && self.lease_generation.load(Ordering::Acquire) == generation
            && self.view().locate(digest) == Locate::Local(epoch)
    }
}
