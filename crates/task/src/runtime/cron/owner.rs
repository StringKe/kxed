use super::{CronPending, CronRecord, CronRuntime, HandoffIntent};
use crate::metrics::{CronOccurrenceOutcome, TaskMetrics};
use crate::{CronOwnership, CronPlacement, TaskSettings};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::time::Instant;

/// `last_ownership` 的三种取值：0 表示尚未观测过，两个非零值分别对应
/// `Owned` / `Foreign`，`Unavailable` 不写这个字段。
const OWNERSHIP_UNKNOWN: u8 = 0;
const OWNERSHIP_OWNED: u8 = 1;
const OWNERSHIP_FOREIGN: u8 = 2;

impl CronRuntime {
    /// engine.rs 的 cron 触发入口：谁触发由 `placement` 判定，这里只做与 `NodeId` 无关的机制性工作。
    /// scan 上限、owner 侧 catch-up 上限、`Foreign`/`seen` 命中时「推进但不触发」，
    /// 以及 `Owned -> Foreign` 翻转处把 handoff 意图追加进 `handoffs`；全程同步、不阻塞。
    pub fn take_due_owned(
        &self,
        now: Instant,
        placement: &dyn CronPlacement,
        settings: &TaskSettings,
        metrics: &TaskMetrics,
        handoffs: &mut Vec<HandoffIntent>,
    ) -> Option<CronPending> {
        let candidates = self.due_candidates(now, settings.cron_scan_limit);
        if !settings.scheduling_enabled {
            // 本进程不进任何 cron 候选集，不查询 placement；但已经持有的本地
            // record 仍然按 `Foreign` 的方式推进，避免哪天重新启用时背上
            // 无界积压（有界积压交给下面的 `Owned` 分支处理）。
            for record in candidates {
                advance_like_foreign(&record, metrics);
            }
            return None;
        }
        let mut transfer_budget = settings.cron_transfer_limit;
        for record in candidates {
            let ownership = placement.ownership(record.id.as_bytes());
            let flipped = observe_ownership(&record, ownership);
            if flipped {
                metrics.record_migration();
            }
            match ownership {
                CronOwnership::Owned => {
                    if let Some(skipped) = record.catch_up_skip(settings.cron_catch_up_limit, now) {
                        record_skipped(metrics, skipped);
                        continue;
                    }
                    let Some((scheduled, _occurrence_id, seen)) = record.peek_owned() else {
                        continue;
                    };
                    if seen {
                        if record.advance_without_seen(scheduled) {
                            record_skipped(metrics, 1);
                        }
                        continue;
                    }
                    if let Some(pending) = record.take_due() {
                        return Some(pending);
                    }
                }
                CronOwnership::Foreign => {
                    // 只在真的刚失去 owner 身份、且本轮预算未耗尽时才发 handoff：
                    // 每次都发会在稳定 `Foreign` 期间对每个 due instant 重复打扰
                    // 新 owner，而这只是一次性优化，不是持续同步。
                    if flipped && transfer_budget > 0 {
                        if let Some(intent) = record.handoff_snapshot() {
                            handoffs.push(intent);
                            transfer_budget -= 1;
                        }
                    }
                    advance_like_foreign(&record, metrics);
                }
                CronOwnership::Unavailable => {
                    record.defer_for_placement(now);
                    metrics.record_placement_unavailable();
                }
            }
        }
        None
    }

    /// 按 due instant 升序取最多 `limit` 条候选，与历史 `take_due` 的排序规则
    /// 一致：同一批 due 记录里最早到期的排在前面被优先处理。
    fn due_candidates(&self, now: Instant, limit: usize) -> Vec<Arc<CronRecord>> {
        let state = self.lock();
        let mut due: Vec<(Instant, Arc<CronRecord>)> = state
            .schedules
            .values()
            .filter_map(|record| record.due().map(|due| (due, record.clone())))
            .filter(|(due, _)| *due <= now)
            .collect();
        drop(state);
        due.sort_by_key(|(due, _)| *due);
        due.truncate(limit);
        due.into_iter().map(|(_, record)| record).collect()
    }
}

/// `Foreign` 与 `scheduling_enabled = false` 共用的推进：读一次 scheduled
/// instant 就地推进 cursor，不写 seen；并发下状态已变化则静默跳过。
fn advance_like_foreign(record: &Arc<CronRecord>, metrics: &TaskMetrics) {
    let Some((scheduled, _occurrence_id, _seen)) = record.peek_owned() else {
        return;
    };
    if record.advance_without_seen(scheduled) {
        record_skipped(metrics, 1);
    }
}

fn record_skipped(metrics: &TaskMetrics, count: usize) {
    for _ in 0..count {
        metrics.record_occurrence(CronOccurrenceOutcome::Skipped);
    }
}

/// 记录这次判定并返回「是否是一次真实的 `Owned <-> Foreign` 翻转」。
/// `Unavailable` 不写 `last_ownership`：候选集暂时不可得不代表归属真的变了，
/// 下一次确定结果应与「上一次确定结果」比较，否则会比较出一次假迁移。
fn observe_ownership(record: &Arc<CronRecord>, ownership: CronOwnership) -> bool {
    let observed = match ownership {
        CronOwnership::Owned => OWNERSHIP_OWNED,
        CronOwnership::Foreign => OWNERSHIP_FOREIGN,
        CronOwnership::Unavailable => return false,
    };
    let previous = record.last_ownership.swap(observed, Ordering::AcqRel);
    previous != OWNERSHIP_UNKNOWN && previous != observed
}
