use super::{CronAdmitReply, CronAdmitRequest, CronRecord, CronRuntime, CronTemplateSnapshot};
use crate::metrics::CronFenceOutcome;
use crate::runtime::RuntimeShared;
use crate::TaskFuture;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// 心跳节拍。它本身不做任何事，只让调度器主循环在正常运行时保持一个已知的
/// 唤醒密度，停摆才有可观测的量。
const HEARTBEAT: Duration = Duration::from_secs(1);

/// 调度器停摆检测。进程被 SIGSTOP、宿主挂起或长时间 GC 之后，本机对集群的
/// 认知已经过期：此刻直接按老 record 触发，可能跑的是别人早就取消掉的计划。
pub(in crate::runtime) struct FenceTimer {
    next: Instant,
    /// 上一拍心跳时 fence 是否武装。没有它，一个长期空闲、不进 timer 的进程
    /// 在注册第一条 schedule 的那一刻就会被判成「停摆了这么久」。
    was_armed: bool,
}

impl FenceTimer {
    pub fn new(now: Instant) -> Self {
        Self {
            next: now + HEARTBEAT,
            was_armed: false,
        }
    }

    /// 有 suspect 待收敛时即使没有 active schedule 也要继续进 timer：确认批次
    /// 靠心跳一拍一拍推进，停在这里 suspect 就永远清不掉。
    pub fn deadline(&self, shared: &RuntimeShared) -> Option<Instant> {
        (self.armed(shared) || shared.cron.has_suspects()).then_some(self.next)
    }

    /// 心跳没到点返回 `None`；到点返回本轮是否检测到停摆，并把心跳推到下一拍。
    /// 调用方两件事都要知道：停摆才置 suspect，但每一拍都要继续推进 suspect 收敛。
    pub fn tick(&mut self, now: Instant, shared: &RuntimeShared) -> Option<bool> {
        if now < self.next {
            return None;
        }
        let armed = self.armed(shared);
        let stalled = self.was_armed
            && armed
            && now.saturating_duration_since(self.next) >= shared.settings.cron_resume_fence;
        self.next = now + HEARTBEAT;
        self.was_armed = armed;
        Some(stalled)
    }

    fn armed(&self, shared: &RuntimeShared) -> bool {
        shared.settings.scheduling_enabled && shared.cron.active_schedules() > 0
    }
}

impl CronRuntime {
    /// 停摆恢复：全部 active record 先失效，等到向对端确认过才恢复触发。
    pub fn mark_all_suspect(&self) -> usize {
        let mut marked = 0;
        for record in self.lock().schedules.values() {
            if record.is_active() && !record.suspect.swap(true, Ordering::AcqRel) {
                marked += 1;
            }
        }
        super::epoch::bump();
        marked
    }

    /// 一批只处理 `cron_transfer_limit` 条，`cron_schedules` 可以是它的几十倍：
    /// 主循环靠这个判断还要不要继续推下一批，否则超出首批的 record 永久 suspect。
    pub fn has_suspects(&self) -> bool {
        self.lock()
            .schedules
            .values()
            .any(|record| record.is_active() && record.is_suspect())
    }

    fn suspects(&self, limit: usize) -> Vec<Arc<CronRecord>> {
        self.lock()
            .schedules
            .values()
            .filter(|record| record.is_active() && record.is_suspect())
            .take(limit)
            .cloned()
            .collect()
    }
}

impl CronRecord {
    pub(in crate::runtime::cron) fn is_suspect(&self) -> bool {
        self.suspect.load(Ordering::Acquire)
    }

    pub(in crate::runtime::cron) fn clear_suspect(&self) {
        self.suspect.store(false, Ordering::Release);
        super::epoch::bump();
    }
}

/// 逐条向 eligible 成员发只读 probe，确认这一代还在不在。probe 不落地任何
/// 状态：只有对端给出的取消结论能停掉本机 record，本机不自行推断取消。
pub(in crate::runtime) fn revalidate_suspects(
    shared: Arc<RuntimeShared>,
) -> TaskFuture<'static, ()> {
    Box::pin(async move {
        let suspects = shared.cron.suspects(shared.settings.cron_transfer_limit);
        for record in suspects {
            let Some(snapshot) = shared.cron.template_snapshot_of(&record) else {
                record.clear_suspect();
                continue;
            };
            let outcome = revalidate(&shared, &record, &snapshot).await;
            shared.metrics.record_cron_fence(outcome);
            shared.notify.notify_one();
        }
    })
}

async fn revalidate(
    shared: &RuntimeShared,
    record: &Arc<CronRecord>,
    snapshot: &CronTemplateSnapshot,
) -> CronFenceOutcome {
    let incarnation = snapshot.incarnation;
    let mut request = CronAdmitRequest::from_snapshot(snapshot);
    request.probe = true;
    let Some(payload) = request.encode() else {
        record.clear_suspect();
        return CronFenceOutcome::Confirmed;
    };
    let round = shared
        .cron_placement
        .probe_schedule(payload, shared.settings.control_deadline())
        .await;
    let decoded = round
        .replies
        .iter()
        .map(|reply| crate::codec::decode_bounded::<CronAdmitReply>(reply).ok())
        .collect::<Option<Vec<_>>>();
    // 失联的成员与解码不了的应答都不是结论。此时保持 suspect 让心跳下一拍重试，
    // 绝不能当成「没人反对」：被网络隔离的进程会就此自行确认然后照常触发。
    let Some(decoded) = decoded.filter(|_| round.unreachable == 0) else {
        return CronFenceOutcome::Unresolved;
    };
    // 一个对端都没有：`N=1` 与「集群里只剩本机有资格调度」都走这里，本机就是
    // 最终权威，确认自己即可。
    if decoded.is_empty() {
        record.clear_suspect();
        return CronFenceOutcome::Confirmed;
    }
    settle_probe(shared, record, snapshot, incarnation, &decoded)
}

fn settle_probe(
    shared: &RuntimeShared,
    record: &Arc<CronRecord>,
    snapshot: &CronTemplateSnapshot,
    incarnation: u64,
    decoded: &[CronAdmitReply],
) -> CronFenceOutcome {
    if let Some(cancelled) =
        CronAdmitReply::max_cancelled(decoded).filter(|latest| *latest >= incarnation)
    {
        shared
            .cron
            .apply_cancel(snapshot.id, cancelled, &shared.metrics);
        record.clear_suspect();
        return CronFenceOutcome::Cancelled;
    }
    // 拒绝方在声明校验处就返回了，没查过自己的 tombstone，与送不到等价。
    if decoded.contains(&CronAdmitReply::Rejected) {
        return CronFenceOutcome::Unresolved;
    }
    if let Some(present) = CronAdmitReply::max_present(decoded).filter(|it| *it > incarnation) {
        record.adopt_incarnation(present);
        record.clear_suspect();
        return CronFenceOutcome::Adopted;
    }
    // 剩下的对端都查过 tombstone 且没有这一代的取消。全是 `Unknown` 时停掉会让对端
    // 冻结期间重启后的 schedule 在全集群消失；确认后由重宣告补回，逐出后复活属于 L2。
    record.clear_suspect();
    CronFenceOutcome::Confirmed
}
