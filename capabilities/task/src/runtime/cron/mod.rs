use crate::capacity::{ByteLease, BytePool};
use crate::cron::{CronOccurrenceId, CronScheduleId};
use crate::entry::Entry;
use crate::registry::ErasedRunner;
use crate::{CronCancelOutcome, TaskId, TaskOptions};
use bytes::Bytes;
use std::any::TypeId;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::SystemTime;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

mod admission;
mod admit;
pub(in crate::runtime) mod background;
pub(in crate::runtime) mod cancel;
mod epoch;
pub(in crate::runtime) mod fence;
mod handoff;
mod owner;
mod record;
#[cfg(test)]
mod tests;
mod tombstone;
pub(crate) use admission::admit_occurrence;
pub(crate) use admit::{
    announce_new_schedule, announce_owned_templates, CronAdmitReply, CronAdmitRequest, CronLabel,
    CronTemplateSnapshot,
};
pub(crate) use handoff::{
    deliver_handoff, send_handoff, HandoffIntent, SeenHandoffReply, SeenHandoffRequest,
};
pub(crate) use record::initial_occurrence;
use tombstone::TombstoneStore;

/// seen window 容量：与 `docs/SPEC.md` 承诺的 8 一致，`record.rs` 的接纳前查重
/// 与 handoff 的合并逻辑共用同一个上限。
pub(crate) const SEEN_LIMIT: usize = 8;

pub(crate) struct CronRuntime {
    state: Mutex<CronRuntimeState>,
    schedule_slots: Arc<Semaphore>,
    template_bytes: BytePool,
    occurrence_slots: Arc<Semaphore>,
    /// 重宣告在全部 schedule 上轮转，单轮只取 `cron_scan_limit` 条，
    /// schedule 数与成员数相乘不会把 mesh 打满。
    announce_cursor: AtomicUsize,
    /// 调度循环每轮都问最早 due，缓存让没有任何写入的空转轮次不再全量扫描 schedule。
    scan: epoch::ScanCache,
}

struct CronRuntimeState {
    schedules: HashMap<CronScheduleId, Arc<CronRecord>>,
    occurrences: HashMap<TaskId, OccurrenceOwnership>,
    /// 已取消代次的有界记录。没有它，一条被确认取消的 schedule 会被任何一个
    /// 还持有旧 record 的成员在下一个重宣告周期原样送回来。
    tombstones: TombstoneStore,
}

struct OccurrenceOwnership {
    record: Weak<CronRecord>,
    _slot: OwnedSemaphorePermit,
}

pub(crate) struct CronRecord {
    pub id: CronScheduleId,
    pub kind: u64,
    pub identity: &'static str,
    pub version: u32,
    pub type_id: TypeId,
    /// 归一化后的 cron 表达式，重宣告时按原样发出，接收侧据它派生同一个 id。
    pub expression: Arc<str>,
    pub label: Option<CronLabel>,
    /// 同内容重建复用同一个 `CronScheduleId`，代次是区分「这一代」与「上一代」
    /// 的唯一依据：旧 handle、迟到的取消与旧代次重宣告都按它判定。
    incarnation: AtomicU64,
    /// 调度器停摆恢复后置位：向对端重新确认之前既不触发也不推进 cursor。
    suspect: AtomicBool,
    /// 有人对这一代做过取消决定。本机 admission 永久失败也会停掉 record，
    /// 但那是单机结论，不能向对端回报「这一代已取消」。
    revoked: AtomicBool,
    /// 本机发起的模板完成过一次发布扇出。发起方在扇出中途被取消时它仍为 false，
    /// 同内容重试据此补做发布，而不是把一条从未宣告的 record 当成已存在返回。
    published: AtomicBool,
    cancelled: AtomicBool,
    cancel_notify: Notify,
    /// `owner.rs` 用它检测 `Owned <-> Foreign` 翻转：0 = 尚未观测过，
    /// 1 = 上次观测为 `Owned`，2 = `Foreign`。只在两次真实判定之间比较，
    /// `Unavailable` 不更新它，避免把「判定暂时不可得」误记成一次迁移。
    last_ownership: AtomicU8,
    state: Mutex<CronRecordState>,
}

struct CronRecordState {
    active: bool,
    admitting: bool,
    schedule: crate::trigger::CompiledCron,
    next_system: Option<SystemTime>,
    next_due: Option<Instant>,
    /// 归属不可得或容量不足时把这条 record 的下一次扫描推后到这里。
    /// 不推进 cursor（fail-closed 要求），只让主循环退避：否则 `next_due` 永远
    /// 停在过去，`sleep_until` 立即返回，调度循环会占满一个核心。
    retry_after: Option<Instant>,
    template: Option<CronTemplate>,
    seen: VecDeque<CronOccurrenceId>,
    occurrences: VecDeque<OccurrenceRef>,
    /// 本进程 `commit` 次数与已应用交接 `revision` 的上确界，单调递增，
    /// 是本进程发出的 handoff 快照所携带的 `revision`；取上确界才让它跨进程
    /// 可比，否则接过高 revision 的进程发出的交接会被下一任判成 Stale。
    revision: u64,
    /// 接收侧已经应用过的最高 handoff `revision`，用来拒绝 late/重复交接。
    applied_revision: u64,
}

struct CronTemplate {
    payload: Bytes,
    runner: Arc<dyn ErasedRunner>,
    options: TaskOptions,
    _slot: OwnedSemaphorePermit,
    _payload_lease: ByteLease,
}

#[derive(Clone, Copy)]
pub(crate) struct OccurrenceRef {
    pub id: CronOccurrenceId,
    pub task_id: TaskId,
}

pub(crate) struct NewCronRecord {
    pub id: CronScheduleId,
    pub kind: u64,
    pub identity: &'static str,
    pub version: u32,
    pub type_id: TypeId,
    pub expression: Arc<str>,
    pub label: Option<CronLabel>,
    pub schedule: crate::trigger::CompiledCron,
    pub next_system: SystemTime,
    pub next_due: Instant,
    pub payload: Bytes,
    pub runner: Arc<dyn ErasedRunner>,
    pub options: TaskOptions,
    pub slot: OwnedSemaphorePermit,
    pub payload_lease: ByteLease,
    /// `None` 表示本机发起，代次由本地已知的最高水位推导；`Some` 是来帧带的
    /// 代次，接收侧必须原样沿用，否则同一条 schedule 在集群里分裂成两代。
    pub incarnation: Option<u64>,
}

impl CronRecord {
    pub fn is_published(&self) -> bool {
        self.published.load(Ordering::Acquire)
    }

    pub fn mark_published(&self) {
        self.published.store(true, Ordering::Release);
    }
}

pub(crate) struct CronPending {
    record: Arc<CronRecord>,
    occurrence_id: CronOccurrenceId,
    scheduled: SystemTime,
    payload: Bytes,
    runner: Arc<dyn ErasedRunner>,
    options: TaskOptions,
}

pub(crate) enum CronAdmissionDone {
    Accepted,
    Retry,
}

impl CronRuntime {
    pub fn new(schedules: usize, occurrences: usize, template_bytes: usize) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(CronRuntimeState {
                schedules: HashMap::new(),
                occurrences: HashMap::new(),
                tombstones: TombstoneStore::new(schedules),
            }),
            schedule_slots: Arc::new(Semaphore::new(schedules)),
            template_bytes: BytePool::new(template_bytes),
            occurrence_slots: Arc::new(Semaphore::new(occurrences)),
            announce_cursor: AtomicUsize::new(0),
            scan: epoch::ScanCache::default(),
        })
    }

    pub fn active_schedules(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .schedules
            .len()
    }

    pub fn active_occurrences(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .occurrences
            .len()
    }

    pub async fn acquire_schedule(
        &self,
        bytes: usize,
    ) -> Option<(OwnedSemaphorePermit, ByteLease)> {
        if !self.template_bytes.accepts(bytes) {
            return None;
        }
        let slot = self.schedule_slots.clone().acquire_owned().await.ok()?;
        let bytes = self.template_bytes.acquire(bytes).await.ok()?;
        Some((slot, bytes))
    }

    pub fn lookup(&self, id: CronScheduleId) -> Option<Arc<CronRecord>> {
        self.lock().schedules.get(&id).cloned()
    }

    pub fn active_of(&self, identity: &str, version: u32) -> Vec<Arc<CronRecord>> {
        let mut records: Vec<_> = self
            .lock()
            .schedules
            .values()
            .filter(|record| record.identity == identity && record.version == version)
            .cloned()
            .collect();
        records.retain(|record| record.is_active());
        records.sort_by_key(|record| record.id);
        records
    }

    pub fn cancel(&self, expected: &Arc<CronRecord>) -> Option<CronCancelOutcome> {
        let mut state = self.lock();
        let record = state.schedules.get(&expected.id)?;
        // 内容相同的新计划会复用 id，旧 handle 和迟到的发布回滚只能取消自己的 record。
        if !Arc::ptr_eq(record, expected) {
            return Some(CronCancelOutcome::AlreadyCancelled);
        }
        let outcome = if record.revoke() {
            CronCancelOutcome::Cancelled
        } else {
            CronCancelOutcome::AlreadyCancelled
        };
        if record.removable() {
            state.schedules.remove(&expected.id);
        }
        Some(outcome)
    }

    pub fn next_due(&self) -> Option<Instant> {
        self.scan.earliest(|| {
            self.lock()
                .schedules
                .values()
                .filter_map(|record| record.due())
                .min()
        })
    }

    pub fn remove_occurrence(&self, task_id: TaskId) {
        let mut state = self.lock();
        let ownership = state.occurrences.remove(&task_id);
        if let Some(record) = ownership.and_then(|item| item.record.upgrade()) {
            record.remove_occurrence(task_id);
            // `record.id` 现在可能已被更高代次的另一条 record 复用，只有当前
            // 槽位仍然是这个已过期 record 本身时才能安全清理它。
            let stale = record.removable()
                && state
                    .schedules
                    .get(&record.id)
                    .is_some_and(|current| Arc::ptr_eq(current, &record));
            if stale {
                state.schedules.remove(&record.id);
            }
        }
    }

    pub fn close(&self) {
        let mut state = self.lock();
        state.schedules.retain(|_, record| {
            record.cancel();
            !record.removable()
        });
    }

    pub fn clear(&self) {
        let mut state = self.lock();
        for record in state.schedules.values() {
            record.cancel();
        }
        state.occurrences.clear();
        state.schedules.clear();
    }

    /// 返回 `true` 表示 occurrence 被正常接纳（cursor 已推进），`false` 表示提交时撞上
    /// 并发状态竞态，走 `retain_failed_admission` 的永久 kill 分支。
    fn publish(
        &self,
        pending: &CronPending,
        entry: &Arc<Entry>,
        slot: OwnedSemaphorePermit,
    ) -> bool {
        let mut state = self.lock();
        if state.occurrences.contains_key(&entry.id) {
            // 已登记 occurrence 不能重复记账；必须推进 cursor，避免原地重复接纳同一 TaskId。
            pending.record.skip_admission(pending.scheduled);
            return true;
        }
        let committed = pending.record.commit(pending, entry.id);
        if !committed {
            pending.record.retain_failed_admission(pending, entry.id);
        }
        state.occurrences.insert(
            entry.id,
            OccurrenceOwnership {
                record: Arc::downgrade(&pending.record),
                _slot: slot,
            },
        );
        committed
    }

    fn abandon(&self, record: &Arc<CronRecord>) {
        record.abandon();
        let mut state = self.lock();
        let stale = record.removable()
            && state
                .schedules
                .get(&record.id)
                .is_some_and(|current| Arc::ptr_eq(current, record));
        if stale {
            state.schedules.remove(&record.id);
        }
    }

    fn lock(&self) -> epoch::Tracked<'_, CronRuntimeState> {
        epoch::Tracked::new(self.state.lock().unwrap_or_else(|error| error.into_inner()))
    }
}
