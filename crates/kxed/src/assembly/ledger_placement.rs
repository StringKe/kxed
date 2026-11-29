//! ledger plugin 的集群分片归属适配器：基于 Fabric HRW 做 fail-closed 归属判定并生成单调 Fencing 令牌。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use kxed_plugins::ledger::{InstalledLedgerPlacement, LedgerOwnership, LedgerPlacement};
use kxed_runtime::fabric::{placement, FabricHandle};
use parking_lot::Mutex;

/// facade 私有归属判定：把账本 `group_id` 喂给 Fabric HRW，`kxed-plugins::ledger` 全程不感知 `NodeId`。
pub(crate) struct FabricLedgerPlacement {
    fabric: FabricHandle,
    next_fence: AtomicU64,
    owned_fences: Mutex<HashMap<String, u64>>,
}

impl FabricLedgerPlacement {
    pub(crate) fn new(fabric: FabricHandle) -> Self {
        let base_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(1, |d| u64::try_from(d.as_millis()).unwrap_or(1).max(1));
        let generation = fabric.local_generation().max(1);
        let initial = base_ms.saturating_mul(1_024).max(generation);
        Self {
            fabric,
            next_fence: AtomicU64::new(initial),
            owned_fences: Mutex::new(HashMap::new()),
        }
    }
}

/// 构造注入句柄，在 `DefaultAssembly::install` 中放进 `AppState` 供 `LedgerPlugin` 自动发现。
pub(crate) fn installed_ledger_placement(fabric: FabricHandle) -> InstalledLedgerPlacement {
    InstalledLedgerPlacement::new(Arc::new(FabricLedgerPlacement::new(fabric)))
}

impl LedgerPlacement for FabricLedgerPlacement {
    fn ownership(&self, group_id: &str) -> LedgerOwnership {
        let digest = placement::key_digest("kxed.ledger", group_id);
        let local = self.fabric.local_id();
        let state = self.fabric.with_placement_schedulers(|nodes, verdict| {
            if !verdict.holds() {
                return None;
            }
            Some(placement::hrw_winner(digest, nodes))
        });

        let mut guard = self.owned_fences.lock();
        match state {
            Some(Some(owner)) if owner == local => {
                let fence = *guard
                    .entry(group_id.to_owned())
                    .or_insert_with(|| self.next_fence.fetch_add(1, Ordering::AcqRel));
                LedgerOwnership::Owned { fence }
            }
            Some(Some(_)) => {
                guard.remove(group_id);
                LedgerOwnership::Foreign
            }
            Some(None) | None => {
                guard.remove(group_id);
                LedgerOwnership::Unavailable
            }
        }
    }
}
