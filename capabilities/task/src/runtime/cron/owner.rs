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
    /// engine.rs 的 cron 触发入口：谁触发由 `placement` 判定，这里只做与 `NodeId`
    /// 无关的机制性工作，全程同步、不阻塞。`budget` 是本轮还能新起多少个 in-flight
    /// occurrence admission：单轮只产出一个会把吞吐钉死在主循环轮数上。
    pub fn take_due_owned(
        &self,
        now: Instant,
        placement: &dyn CronPlacement,
        settings: &TaskSettings,
        metrics: &TaskMetrics,
        handoffs: &mut Vec<HandoffIntent>,
        budget: usize,
    ) -> Vec<CronPending> {
        // 最早 due 还在未来时不会有候选，跳过对全部 schedule 的扫描。
        if self.next_due().is_none_or(|due| due > now) {
            return Vec::new();
        }
        let candidates = self.due_candidates(now, settings.cron_scan_limit);
        let mut pendings = Vec::new();
        if !settings.scheduling_enabled {
            // 本进程不进任何 cron 候选集，不查询 placement；但已经持有的本地
            // record 仍然按 `Foreign` 的方式推进，避免哪天重新启用时背上
            // 无界积压。
            for record in candidates {
                advance_like_foreign(&record, settings.cron_catch_up_limit, now, metrics);
            }
            return pendings;
        }
        let mut transfer_budget = settings.cron_transfer_limit;
        for record in candidates {
            if pendings.len() >= budget {
                break;
            }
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
                        pendings.push(pending);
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
                    advance_like_foreign(&record, settings.cron_catch_up_limit, now, metrics);
                }
                CronOwnership::Unavailable => {
                    record.defer_for_placement(now);
                    metrics.record_placement_unavailable();
                }
            }
        }
        pendings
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

/// `Foreign` 与 `scheduling_enabled = false` 共用的推进：就地推进 cursor 不写 seen，
/// 并发下状态已变化则静默跳过。非触发分支同样受 `cron_catch_up_limit` 约束，
/// 积压超限时直接跳到 `next_after(now)`，否则恢复期要逐个 instant 空转追赶。
fn advance_like_foreign(
    record: &Arc<CronRecord>,
    catch_up_limit: usize,
    now: Instant,
    metrics: &TaskMetrics,
) {
    if let Some(skipped) = record.catch_up_skip(catch_up_limit, now) {
        record_skipped(metrics, skipped);
        return;
    }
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

/// 退出交接的归属依据：退出期间成员视图可能已剔除本机或退化为 `Unavailable`，
/// 这一刻的实时 placement 不能代表本机持有过哪些 schedule，只能以调度器主循环最后一次确定判定为准。
pub(in crate::runtime::cron) fn was_owned(record: &CronRecord) -> bool {
    record.last_ownership.load(Ordering::Acquire) == OWNERSHIP_OWNED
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
