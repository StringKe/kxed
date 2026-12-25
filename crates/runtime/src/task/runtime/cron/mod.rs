use crate::task::capacity::{ByteLease, BytePool};
use crate::task::cron::{CronOccurrenceId, CronScheduleId};
use crate::task::registry::ErasedRunner;
use crate::task::sync::{Arc as SyncArc, Mutex};
use crate::task::{CronCancelOutcome, TaskId, TaskOptions};
use bytes::Bytes;
use std::any::TypeId;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::time::SystemTime;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

mod admission;
mod admit;
pub(in crate::task::runtime) mod background;
pub(in crate::task::runtime) mod cancel;
mod epoch;
pub(in crate::task::runtime) mod fence;
mod handoff;
mod occurrences;
mod owner;
mod record;
#[cfg(test)]
mod tests;
mod tombstone;
pub(crate) use admission::admit_occurrence;
pub(crate) use admit::{
    CronAdmitReply, CronAdmitRequest, CronLabel, CronTemplateSnapshot, announce_new_schedule,
    announce_owned_templates,
};
pub(crate) use handoff::{
    HandoffIntent, SeenHandoffReply, SeenHandoffRequest, deliver_handoff, send_handoff,
};
use occurrences::OccurrenceOwnership;
pub(crate) use record::initial_occurrence;
use tombstone::TombstoneStore;

/// seen window 容量：覆盖短暂的归属切换窗口与乱序到达，接纳前查重与交接合入共用此上限。
pub(crate) const SEEN_LIMIT: usize = 8;

pub(crate) struct CronRuntime {
    state: Mutex<CronRuntimeState>,
    schedule_slots: Arc<Semaphore>,
    template_bytes: BytePool,
    occurrence_slots: Arc<Semaphore>,
    /// 重宣告在全部计划上轮转，单轮至多取 `cron_scan_limit` 条以控制网络扇出。
    announce_cursor: AtomicUsize,
    /// 缓存最早到期时刻，避免无写入轮次扫描整张计划表。
    scan: SyncArc<epoch::EpochCache>,
}

struct CronRuntimeState {
    schedules: HashMap<CronScheduleId, Arc<CronRecord>>,
    occurrences: HashMap<TaskId, OccurrenceOwnership>,
    paused: HashSet<CronScheduleId>,
    /// 已取消代次的有界墓碑表，拦截其他成员在重宣告周期中发来的低代次计划。
    tombstones: TombstoneStore,
}

pub(crate) struct CronRecord {
    pub id: CronScheduleId,
    pub kind: u64,
    pub task: &'static str,
    pub version: u32,
    pub type_id: TypeId,
    /// 归一化后的 Cron 表达式，重宣告时原样发出以便接收侧派生同一 ID。
    pub expression: Arc<str>,
    pub label: Option<CronLabel>,
    /// 计划代次：同内容重建复用 `CronScheduleId`，句柄取消与重宣告均按代次比对。
    incarnation: AtomicU64,
    /// 调度器停摆恢复后置位，完成对端确认前暂停触发与推进游标。
    suspect: fence::Suspect,
    /// 修改记录状态或清除 suspect 时推进，驱动扫描缓存失效。
    epoch: SyncArc<epoch::EpochCache>,
    /// 标记当前代次收到过显式取消；本机准入永久失败仅在本地停用记录，不对外回报已取消。
    revoked: AtomicBool,
    /// 标记本机发起的模板已完成首次发布扇出；中途取消时保持为 `false`，支持同内容重试补发。
    published: AtomicBool,
    cancelled: AtomicBool,
    cancel_notify: Notify,
    /// 记录最近一次真实归属判定（0 未观测、1 `Owned`、2 `Foreign`）；`Unavailable` 保持原值。
    last_ownership: AtomicU8,
    state: Mutex<CronRecordState>,
}

struct CronRecordState {
    active: bool,
    admitting: bool,
    schedule: crate::task::trigger::CompiledCron,
    next_system: Option<SystemTime>,
    next_due: Option<Instant>,
    /// 归属未知或容量不足时的退避截止点：保留原游标满足 fail-closed，同时避免主循环对已到期时刻空转唤醒。
    retry_after: Option<Instant>,
    template: Option<CronTemplate>,
    seen: VecDeque<CronOccurrenceId>,
    occurrences: VecDeque<OccurrenceRef>,
    /// 本进程提交次数与已合入交接 `revision` 的上确界，保证跨进程交接序号单调可比。
    revision: u64,
    /// 接收侧已应用的最高交接 `revision`，用于拒绝乱序或重复交接。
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
    pub task: &'static str,
    pub version: u32,
    pub type_id: TypeId,
    pub expression: Arc<str>,
    pub label: Option<CronLabel>,
    pub schedule: crate::task::trigger::CompiledCron,
    pub next_system: SystemTime,
    pub next_due: Instant,
    pub payload: Bytes,
    pub runner: Arc<dyn ErasedRunner>,
    pub options: TaskOptions,
    pub slot: OwnedSemaphorePermit,
    pub payload_lease: ByteLease,
    /// `None` 表示本机发起并按本地高水位分配代次；`Some` 表示沿用来帧携带的代次。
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
                paused: HashSet::new(),
                tombstones: TombstoneStore::new(schedules),
            }),
            schedule_slots: Arc::new(Semaphore::new(schedules)),
            template_bytes: BytePool::new(template_bytes),
            occurrence_slots: Arc::new(Semaphore::new(occurrences)),
            announce_cursor: AtomicUsize::new(0),
            scan: SyncArc::new(epoch::EpochCache::default()),
        })
    }

    pub fn active_schedules(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .schedules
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

    pub fn get(&self, id: CronScheduleId) -> Option<Arc<CronRecord>> {
        self.lock().schedules.get(&id).cloned()
    }

    pub fn active_of(&self, task: &str, version: u32) -> Vec<Arc<CronRecord>> {
        let mut records: Vec<_> = self
            .lock()
            .schedules
            .values()
            .filter(|record| record.task == task && record.version == version)
            .cloned()
            .collect();
        records.retain(|record| record.is_active());
        records.sort_by_key(|record| record.id);
        records
    }

    pub fn cancel(&self, expected: &Arc<CronRecord>) -> Option<CronCancelOutcome> {
        let mut state = self.lock();
        let record = state.schedules.get(&expected.id)?;
        // 同内容重建的计划会复用 ID，句柄与发布回滚仅作用于其自身绑定的 record。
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

    pub fn apply_paused(&self, paused: &HashSet<CronScheduleId>) -> bool {
        let mut state = self.lock();
        if state.paused == *paused {
            return false;
        }
        state.paused = paused.clone();
        true
    }

    pub fn is_paused(&self, id: CronScheduleId) -> bool {
        self.lock().paused.contains(&id)
    }

    pub fn next_due(&self) -> Option<Instant> {
        self.scan.earliest(|| {
            let state = self.lock();
            state
                .schedules
                .values()
                .filter(|record| !state.paused.contains(&record.id))
                .filter_map(|record| record.due())
                .min()
        })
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
}
