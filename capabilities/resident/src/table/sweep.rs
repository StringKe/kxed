//! 差分 sweep 的轮转计划。快照按 key digest 排序成一个环，每一轮从上一次采到的位置接着走满一整圈：
//! 视图变化只开启新一轮、不把游标拨回环首，所以不论视图变得多频繁，每条记录都在有界次数的采样内被采到。

use super::{ActiveEntry, ResidentKey, ResidentTable, SweepBatch};
use std::sync::atomic::Ordering;

/// `SweepPlan::round` 的「还没有计划」哨兵；`sweep_round` 永不取这个值，因此
/// 第一次采样总会先拍一份快照。
pub(super) const NO_PLAN_ROUND: u64 = 0;

/// 快照里的一条记录：环上位置（digest）、所在分片与表键。
type SweepKey = ([u8; 16], usize, ResidentKey);

/// 一轮差分 sweep 的迭代计划。轮次开始时一次性拍下全部 key，之后每次采样只
/// 从游标继续走 `limit` 条；没有它，每次采样都要从第 0 个分片重扫全表，跑完
/// 一轮的代价是 O(n²)。
#[derive(Default)]
pub(super) struct SweepPlan {
    round: u64,
    keys: Vec<SweepKey>,
    start: usize,
    visited: usize,
    /// 环上最后采到的位置；新一轮从它之后开始，快照重拍也不丢失进度。
    resume_after: Option<[u8; 16]>,
}

impl ResidentTable {
    /// 视图变化后开启新一轮 sweep：上一轮的覆盖结论按旧候选集做出，全部 slot 都要按新视图重新判定一次。
    /// 新一轮重拍快照，但从上一轮停下的位置接着转一整圈，而不是回到环首。
    pub fn begin_sweep_round(&self) {
        self.advance_round();
    }

    fn advance_round(&self) {
        let round = self.sweep_round.load(Ordering::Relaxed);
        self.sweep_round.store(
            round.wrapping_add(1).max(NO_PLAN_ROUND + 1),
            Ordering::Relaxed,
        );
    }

    /// watch loop 差分 pass 用：至多采样 `limit` 条本轮还没采过的已激活记录，走满一整圈就自动进入下一轮并报告 `completed`。sweep 不承担安全性，跳过的记录会在自己的下一次调用里被 `locate_existing()` 正确处理。
    /// 每轮第一次调用拍一份按 digest 排序的快照（O(n log n)），之后每次调用只走 `limit` 条（O(limit)）；快照上界是 `instances_limit` 条记录，与已激活实体同数量级。
    /// 游标只沿环前进，开启新一轮也不回退，所以任意时刻起至多 `ceil(n / limit) + 1` 次采样，快照里的每条记录都会被采到；快照之后新插入的 slot 下一轮才轮到，查不到的 slot 跳过且不消耗 `limit`。
    pub fn sample_active(&self, limit: usize) -> SweepBatch {
        let round = self.sweep_round.load(Ordering::Relaxed);
        let mut guard = self.sweep_plan.lock();
        let plan = &mut *guard;
        if plan.round != round {
            let keys = self.snapshot_keys();
            plan.start = plan.resume_after.map_or(0, |last| {
                keys.partition_point(|(digest, ..)| *digest <= last)
            });
            plan.keys = keys;
            plan.visited = 0;
            plan.round = round;
        }
        let mut entries = Vec::new();
        while plan.visited < plan.keys.len() && entries.len() < limit {
            let (digest, shard_index, key) =
                &plan.keys[(plan.start + plan.visited) % plan.keys.len()];
            plan.visited += 1;
            plan.resume_after = Some(*digest);
            let shard = self.shards[*shard_index].read();
            if let Some(slot) = shard.get(key) {
                entries.push(ActiveEntry {
                    key_digest: slot.key_digest,
                    relocate: slot.relocate.clone(),
                    ownership: slot.ownership.clone(),
                });
            }
        }
        let completed = plan.visited >= plan.keys.len();
        if completed {
            // 下一次采样一定重拍快照；这里释放 key 克隆，稳定视图下不再持有一整份快照，`resume_after` 保留进度。
            plan.keys = Vec::new();
            self.advance_round();
        }
        SweepBatch { entries, completed }
    }

    #[cfg(test)]
    pub(super) fn sweep_snapshot_len(&self) -> usize {
        self.sweep_plan.lock().keys.len()
    }

    fn snapshot_keys(&self) -> Vec<SweepKey> {
        let mut keys = Vec::with_capacity(self.active());
        for (index, shard) in self.shards.iter().enumerate() {
            keys.extend(
                shard
                    .read()
                    .iter()
                    .map(|(key, slot)| (slot.key_digest, index, key.clone())),
            );
        }
        keys.sort_unstable_by_key(|(digest, ..)| *digest);
        keys
    }
}
