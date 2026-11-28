use crate::fabric::NodeId;
use crate::presence::types::{FULL_SYNC_INTERVAL, RECONCILE_INTERVAL};
use std::collections::HashMap;
use std::time::Instant;

/// 表满或持续拒收的对端每轮都会让整份快照重发一遍；按对端指数退避到全量周期为止，成功或换代后清零。
#[derive(Default)]
pub(super) struct SyncBackoff(HashMap<NodeId, Retry>);

struct Retry {
    generation: u64,
    failures: u32,
    retry_at: Instant,
}

impl SyncBackoff {
    pub(super) fn waiting(&self, node: NodeId, generation: u64, now: Instant) -> bool {
        self.0
            .get(&node)
            .is_some_and(|retry| retry.generation == generation && now < retry.retry_at)
    }

    /// 第一次失败仍在下一个 tick 重试，与瞬时拥塞的修复时延一致；此后每次翻倍，封顶 `FULL_SYNC_INTERVAL`。
    pub(super) fn failed(&mut self, node: NodeId, generation: u64, now: Instant) {
        let retry = self.0.entry(node).or_insert(Retry {
            generation,
            failures: 0,
            retry_at: now,
        });
        if retry.generation != generation {
            retry.generation = generation;
            retry.failures = 0;
        }
        retry.failures = retry.failures.saturating_add(1);
        let steps = (1_u32 << retry.failures.saturating_sub(1).min(5)) - 1;
        retry.retry_at = now
            + RECONCILE_INTERVAL
                .saturating_mul(steps)
                .min(FULL_SYNC_INTERVAL);
    }

    pub(super) fn succeeded(&mut self, node: NodeId) {
        self.0.remove(&node);
    }

    pub(super) fn retain_live(&mut self, live: &HashMap<NodeId, u64>) {
        self.0
            .retain(|node, retry| live.get(node) == Some(&retry.generation));
    }
}
