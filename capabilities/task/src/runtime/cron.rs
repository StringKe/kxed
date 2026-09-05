use crate::capacity::{ByteLease, BytePool};
use crate::cron::{CronOccurrenceId, CronScheduleId};
use crate::entry::Entry;
use crate::registry::ErasedRunner;
use crate::{CronCancelOutcome, TaskId, TaskOptions};
use bytes::Bytes;
use std::any::TypeId;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize};
use std::sync::{Arc, Mutex, Weak};
use std::time::SystemTime;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

mod admission;
mod admit;
mod handoff;
mod owner;
mod record;
#[cfg(test)]
mod tests;
pub(crate) use admission::admit_occurrence;
pub(crate) use admit::{
    announce_new_schedule, announce_owned_templates, CronAdmitReply, CronAdmitRequest,
    CronTemplateSnapshot,
};
pub(crate) use handoff::{
    deliver_handoff, send_handoff, HandoffIntent, SeenHandoffReply, SeenHandoffRequest,
};
pub(crate) use record::initial_occurrence;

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
}

#[derive(Default)]
struct CronRuntimeState {
    schedules: HashMap<CronScheduleId, Arc<CronRecord>>,
    occurrences: HashMap<TaskId, OccurrenceOwnership>,
}

struct OccurrenceOwnership {
    record: Weak<CronRecord>,
    _slot: OwnedSemaphorePermit,
}

pub(crate) struct CronRecord {
    pub id: CronScheduleId,
    pub kind: u16,
    pub identity: &'static str,
    pub version: u32,
    pub type_id: TypeId,
    /// 归一化后的 cron 表达式，重宣告时按原样发出，接收侧据它派生同一个 id。
    pub expression: Arc<str>,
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
    schedule: cron::Schedule,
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
    pub kind: u16,
    pub identity: &'static str,
    pub version: u32,
    pub type_id: TypeId,
    pub expression: Arc<str>,
    pub schedule: cron::Schedule,
    pub next_system: SystemTime,
    pub next_due: Instant,
    pub payload: Bytes,
    pub runner: Arc<dyn ErasedRunner>,
    pub options: TaskOptions,
    pub slot: OwnedSemaphorePermit,
    pub payload_lease: ByteLease,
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
            state: Mutex::new(CronRuntimeState::default()),
            schedule_slots: Arc::new(Semaphore::new(schedules)),
            template_bytes: BytePool::new(template_bytes),
            occurrence_slots: Arc::new(Semaphore::new(occurrences)),
            announce_cursor: AtomicUsize::new(0),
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

    /// 同 id 去重必须与插入在同一个锁区间：本机 `schedule_cron` 与入站
    /// `accept_cron_admit` 会真正并行穿过 `insert_cron_template` 的 lookup。
    /// `false` 表示命中既有 active record，`new` 随函数结束归还 slot 与 lease。
    pub fn insert(&self, new: NewCronRecord) -> (Arc<CronRecord>, bool) {
        let mut state = self.lock();
        if let Some(existing) = state.schedules.get(&new.id) {
            if existing.is_active() {
                return (existing.clone(), false);
            }
        }
        let record = Arc::new(CronRecord {
            id: new.id,
            kind: new.kind,
            identity: new.identity,
            version: new.version,
            type_id: new.type_id,
            expression: new.expression,
            cancelled: AtomicBool::new(false),
            cancel_notify: Notify::new(),
            last_ownership: AtomicU8::new(0),
            state: Mutex::new(CronRecordState {
                active: true,
                admitting: false,
                schedule: new.schedule,
                next_system: Some(new.next_system),
                next_due: Some(new.next_due),
                retry_after: None,
                template: Some(CronTemplate {
                    payload: new.payload,
                    runner: new.runner,
                    options: new.options,
                    _slot: new.slot,
                    _payload_lease: new.payload_lease,
                }),
                seen: VecDeque::with_capacity(SEEN_LIMIT),
                occurrences: VecDeque::new(),
                revision: 0,
                applied_revision: 0,
            }),
        });
        state.schedules.insert(new.id, record.clone());
        (record, true)
    }

    pub fn lookup(&self, id: CronScheduleId) -> Option<Arc<CronRecord>> {
        self.lock().schedules.get(&id).cloned()
    }

    /// `schedule_cron` 幂等命中一条已 cancel、仅为 result TTL 保留的 record 时调用：
    /// 腾出 id 槽位以便正常插入新 record。`ptr_eq` 守卫避免误删并发场景下已经
    /// 被替换成另一个 record 的同 id 槽位（见 `remove_occurrence` 同类守卫）。
    pub fn remove_stale(&self, record: &Arc<CronRecord>) {
        let mut state = self.lock();
        if state
            .schedules
            .get(&record.id)
            .is_some_and(|current| Arc::ptr_eq(current, record))
        {
            state.schedules.remove(&record.id);
        }
    }

    pub fn cancel(&self, expected: &Arc<CronRecord>) -> Option<CronCancelOutcome> {
        let mut state = self.lock();
        let record = state.schedules.get(&expected.id)?;
        // 内容相同的新计划会复用 id，旧 handle 和迟到的发布回滚只能取消自己的 record。
        if !Arc::ptr_eq(record, expected) {
            return Some(CronCancelOutcome::AlreadyCancelled);
        }
        let outcome = if record.cancel() {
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
        self.lock()
            .schedules
            .values()
            .filter_map(|record| record.due())
            .min()
    }

    pub fn remove_occurrence(&self, task_id: TaskId) {
        let mut state = self.lock();
        let ownership = state.occurrences.remove(&task_id);
        if let Some(record) = ownership.and_then(|item| item.record.upgrade()) {
            record.remove_occurrence(task_id);
            // `record.id` 现在可能已被 `remove_stale` 之后插入的另一个 record 复用，
            // 只有当前槽位仍然是这个已过期 record 本身时才能安全清理它。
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

    fn lock(&self) -> std::sync::MutexGuard<'_, CronRuntimeState> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }
}
