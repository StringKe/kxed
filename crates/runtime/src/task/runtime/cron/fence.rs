use super::epoch::EpochCache;
use super::{CronAdmitReply, CronAdmitRequest, CronRecord, CronRuntime, CronTemplateSnapshot};
use crate::task::TaskFuture;
use crate::task::metrics::CronFenceOutcome;
use crate::task::runtime::RuntimeShared;
use crate::task::sync::Arc as SyncArc;
use crate::task::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// 计划记录的停摆待确认标记：置位与清除均推进扫描缓存代次，确保下次扫描重新计算到期时刻。
pub(in crate::task::runtime::cron) struct Suspect {
    flag: AtomicBool,
    epoch: SyncArc<EpochCache>,
}

impl Suspect {
    pub fn new(epoch: SyncArc<EpochCache>) -> Self {
        Self {
            flag: AtomicBool::new(false),
            epoch,
        }
    }

    pub fn is_set(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }

    /// 只有真正从 false 翻到 true 才返回 true。
    pub fn mark(&self) -> bool {
        !self.flag.swap(true, Ordering::AcqRel)
    }

    pub fn clear(&self) {
        self.flag.store(false, Ordering::Release);
        self.epoch.bump();
    }
}

/// 调度器心跳间隔。
const HEARTBEAT: Duration = Duration::from_secs(1);

/// 调度器停摆检测器：当进程发生挂起（如 SIGSTOP、宿主休眠或长时间阻塞）恢复后，先向对端核验代次状态再恢复触发。
pub(in crate::task::runtime) struct FenceTimer {
    next: Instant,
    /// 记录上一拍心跳时围栏是否已激活，防止空闲进程首次注册计划时误判为停摆。
    was_armed: bool,
}

impl FenceTimer {
    pub fn new(now: Instant) -> Self {
        Self {
            next: now + HEARTBEAT,
            was_armed: false,
        }
    }

    /// 暂停领取后恢复调度时重算心跳起点，避免把主动预排空误判为进程停摆。
    pub fn reset(&mut self, now: Instant) {
        self.next = now + HEARTBEAT;
        self.was_armed = false;
    }

    /// 仍有存疑记录待收敛时保持心跳定时器激活，按拍推进确认批次直至清零。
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
            if record.is_active() && record.suspect.mark() {
                marked += 1;
            }
        }
        self.scan.bump();
        marked
    }

    /// 判断是否仍有待确认的活跃记录，供主循环跨多拍分批推进超出单批上限的存疑集合。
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
    pub(in crate::task::runtime::cron) fn is_suspect(&self) -> bool {
        self.suspect.is_set()
    }

    pub(in crate::task::runtime::cron) fn clear_suspect(&self) {
        self.suspect.clear();
    }
}

/// 向具备调度资格的对端发送只读探针核验当前代次状态；探针不落地记录，仅在对端确认已取消时停用本地记录。
pub(in crate::task::runtime) fn revalidate_suspects(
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
        .probe_schedule(payload, shared.settings.control_timeout())
        .await;
    let decoded = round
        .replies
        .iter()
        .map(|reply| crate::task::codec::decode_bounded::<CronAdmitReply>(reply).ok())
        .collect::<Option<Vec<_>>>();
    // 存在失联成员或无法解码的应答时保持存疑等待下一拍重试，防止被网络隔离的节点自行确认恢复触发。
    let Some(decoded) = decoded.filter(|_| round.unreachable == 0) else {
        return CronFenceOutcome::Unresolved;
    };
    // 无任何调度对端（单节点或仅本机具备调度资格）时直接确认本机记录。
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
    // 对端均已查询墓碑且无当前代次的取消记录，确认本机记录有效并由后续重宣告补齐对端状态。
    record.clear_suspect();
    CronFenceOutcome::Confirmed
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::Suspect;
    use crate::task::runtime::cron::epoch::EpochCache;
    use loom::sync::Arc;
    use loom::sync::atomic::{AtomicBool, Ordering};
    use loom::thread;
    use std::time::Duration;
    use tokio::time::Instant;

    /// 清除标志之后开始的扫描不复用清除前的缓存结果。
    #[test]
    fn clearing_the_flag_invalidates_the_cached_scan() {
        loom::model(|| {
            let cache = Arc::new(EpochCache::default());
            let suspect = Arc::new(Suspect::new(cache.clone()));
            suspect.mark();
            let stale = Instant::now();
            let fresh = stale + Duration::from_secs(3600);
            assert_eq!(cache.earliest(|| Some(stale)), Some(stale));

            let done = Arc::new(AtomicBool::new(false));
            let writer = {
                let (suspect, done) = (suspect.clone(), done.clone());
                thread::spawn(move || {
                    suspect.clear();
                    done.store(true, Ordering::Release);
                })
            };
            let reader = {
                let (cache, done) = (cache.clone(), done.clone());
                thread::spawn(move || {
                    if done.load(Ordering::Acquire) {
                        assert_eq!(cache.earliest(|| Some(fresh)), Some(fresh));
                    }
                })
            };
            writer.join().unwrap();
            reader.join().unwrap();
            assert_eq!(cache.earliest(|| Some(fresh)), Some(fresh));
        });
    }

    /// 两个并发置位只有一个拿到 false 到 true 的翻转。
    #[test]
    fn concurrent_marks_report_one_transition() {
        loom::model(|| {
            let suspect = Arc::new(Suspect::new(Arc::new(EpochCache::default())));
            let mark = || {
                let suspect = suspect.clone();
                thread::spawn(move || suspect.mark())
            };
            let first = mark();
            let second = mark();
            let first = first.join().unwrap();
            let second = second.join().unwrap();
            assert!(first ^ second);
            assert!(suspect.is_set());
        });
    }
}
