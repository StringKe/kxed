use super::tombstone::TombstoneState;
use super::{
    CronAdmitReply, CronRecord, CronRecordState, CronRuntime, CronRuntimeState, CronTemplate,
    NewCronRecord, SEEN_LIMIT,
};
use crate::task::cron::CronScheduleId;
use crate::task::cron::protocol::{
    CronCancelReply, CronCancelRequest, CronCancelStart, CronInsert,
};
use crate::task::metrics::{CronCancelResult, TaskMetrics};
use crate::task::runtime::RuntimeShared;
use crate::task::sync::Mutex;
use crate::task::{CronPlacement, TaskFuture};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64};
use std::time::Duration;
use tokio::sync::Notify;

impl CronRuntime {
    /// 在同一锁区间内完成同 ID 去重、代次比较与插入；未插入时 `new` 随作用域释放归还配额。
    pub fn insert(&self, new: NewCronRecord) -> CronInsert {
        let mut state = self.lock();
        let existing = state.schedules.get(&new.id).cloned();
        let active = existing
            .as_ref()
            .filter(|record| record.is_active())
            .cloned();
        let dead = dead_high_water(&mut state, new.id, existing.as_ref());
        let incoming = match new.incarnation {
            Some(incarnation) => incarnation,
            None => match &active {
                // 本机重复注册同一份内容：复用当前代次，不制造新代次。
                Some(active) => return CronInsert::Present(active.clone()),
                // 取消代次来自对端 wire，已到 u64 上限时不存在更高代次，只能按已取消收口。
                None => match dead.map_or(Some(0), |high| high.checked_add(1)) {
                    Some(next) => next,
                    None => return CronInsert::Cancelled(u64::MAX),
                },
            },
        };
        if let Some(active) = &active {
            if incoming <= active.incarnation() {
                return CronInsert::Present(active.clone());
            }
        }
        if let Some(dead) = dead {
            if incoming <= dead {
                return CronInsert::Cancelled(dead);
            }
        }
        // 更高代次替换本地活跃记录时仅在本地停用，不写入墓碑且不对外扇出取消。
        if let Some(active) = &active {
            active.cancel();
        }
        state.tombstones.remove_settled(new.id);
        let record = build_record(new, incoming, self.scan.clone());
        state.schedules.insert(record.id, record.clone());
        CronInsert::Fresh(record)
    }

    /// 只读探测目标代次在本地的状态，不修改任何记录。
    pub fn probe(&self, id: CronScheduleId, incoming: u64) -> CronAdmitReply {
        let mut state = self.lock();
        let existing = state.schedules.get(&id).cloned();
        if let Some(active) = existing.as_ref().filter(|record| record.is_active()) {
            let local = active.incarnation();
            if incoming <= local {
                return CronAdmitReply::Present(local);
            }
        }
        match dead_high_water(&mut state, id, existing.as_ref()) {
            Some(dead) if incoming <= dead => CronAdmitReply::Cancelled(dead),
            _ => CronAdmitReply::Unknown,
        }
    }

    /// 在同一锁区间内读取代次、停用本地记录并写入 `Pending` 墓碑，防止并发采纳新代次导致取消丢失。
    pub fn begin_cancel(
        &self,
        expected: &Arc<CronRecord>,
        metrics: &TaskMetrics,
    ) -> CronCancelStart {
        let id = expected.id;
        let mut state = self.lock();
        // 同内容重建的计划复用同一 ID，句柄仅能取消其自身绑定的记录。
        match state.schedules.get(&id) {
            Some(record) if !Arc::ptr_eq(record, expected) => {
                return CronCancelStart::Superseded;
            }
            _ => {}
        }
        let incarnation = expected.incarnation();
        let tombstone = state.tombstones.touch(id);
        if tombstone.is_some_and(|entry| entry.incarnation > incarnation) {
            return CronCancelStart::Superseded;
        }
        if tombstone.is_some_and(|entry| {
            entry.state == TombstoneState::Passive && entry.incarnation >= incarnation
        }) {
            return CronCancelStart::Settled;
        }
        let killed_live = expected.revoke();
        if expected.removable() {
            state.schedules.remove(&id);
        }
        record_eviction(
            state
                .tombstones
                .put(id, incarnation, TombstoneState::Pending, killed_live),
            metrics,
        );
        CronCancelStart::Pending {
            incarnation,
            killed_live,
        }
    }

    /// 扇出全部确认后将墓碑由 `Pending` 转为 `Passive`，返回是否实际终止过活跃记录。
    pub fn settle_cancel(&self, id: CronScheduleId, incarnation: u64) -> Option<bool> {
        self.lock().tombstones.settle(id, incarnation)
    }

    /// 处理入站 `KIND_TASK_CRON_CANCEL`：本地代次不高于入站帧时停用记录并写入 `Passive` 墓碑，更高代次时返回 `StaleIncarnation`。
    pub fn apply_cancel(
        &self,
        id: CronScheduleId,
        incoming: u64,
        metrics: &TaskMetrics,
    ) -> CronCancelReply {
        let mut state = self.lock();
        if state
            .tombstones
            .touch(id)
            .is_some_and(|entry| entry.incarnation > incoming)
        {
            return CronCancelReply::StaleIncarnation;
        }
        let record = state.schedules.get(&id).cloned();
        let mut killed_live = false;
        let reply = match &record {
            Some(record) if record.incarnation() > incoming => {
                return CronCancelReply::StaleIncarnation;
            }
            Some(record) => {
                killed_live = record.revoke();
                if record.removable() {
                    state.schedules.remove(&id);
                }
                CronCancelReply::Cancelled
            }
            None => CronCancelReply::NotFound,
        };
        record_eviction(
            state
                .tombstones
                .put(id, incoming, TombstoneState::Passive, killed_live),
            metrics,
        );
        reply
    }

    pub fn pending_cancels(&self, limit: usize) -> Vec<(CronScheduleId, u64)> {
        self.lock().tombstones.pending(limit)
    }

    /// 执行一轮取消扇出：仅当 `unreachable == 0` 且全部应答解码成功时返回 `true`，否则保留 `Pending` 待后续周期重试。
    pub async fn cancel_round(
        &self,
        placement: &dyn CronPlacement,
        deadline: Duration,
        id: CronScheduleId,
        incarnation: u64,
    ) -> bool {
        let request = CronCancelRequest {
            schedule_id: id,
            incarnation,
        };
        let Some(payload) = request.encode() else {
            return false;
        };
        let round = placement.cancel_schedule(payload, deadline).await;
        round.unreachable == 0
            && round
                .replies
                .iter()
                .all(|reply| crate::task::codec::decode_bounded::<CronCancelReply>(reply).is_ok())
    }
}

/// 读取指定 ID 已确认取消的最高代次（取已撤销记录与墓碑的较大者，并同步刷新墓碑 LRU）。
fn dead_high_water(
    state: &mut CronRuntimeState,
    id: CronScheduleId,
    existing: Option<&Arc<CronRecord>>,
) -> Option<u64> {
    let stale = existing
        .filter(|record| record.is_revoked())
        .map(|record| record.incarnation());
    let tombstone = state.tombstones.touch(id).map(|entry| entry.incarnation);
    stale.into_iter().chain(tombstone).max()
}

fn record_eviction(evicted: Option<TombstoneState>, metrics: &TaskMetrics) {
    if let Some(state) = evicted {
        metrics.record_tombstone_evict(state == TombstoneState::Pending);
    }
}

fn build_record(
    new: NewCronRecord,
    incarnation: u64,
    epoch: crate::task::sync::Arc<super::epoch::EpochCache>,
) -> Arc<CronRecord> {
    let published = new.incarnation.is_some();
    Arc::new(CronRecord {
        id: new.id,
        kind: new.kind,
        task: new.task,
        version: new.version,
        type_id: new.type_id,
        expression: new.expression,
        label: new.label,
        incarnation: AtomicU64::new(incarnation),
        suspect: super::fence::Suspect::new(epoch.clone()),
        epoch,
        revoked: AtomicBool::new(false),
        published: AtomicBool::new(published),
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
    })
}

/// 在每个重宣告周期幂等补发尚未收敛的取消请求，防止发起节点在扇出中途退出导致取消中断。
pub(in crate::task::runtime) fn retry_pending_cancels(
    shared: Arc<RuntimeShared>,
) -> TaskFuture<'static, ()> {
    Box::pin(async move {
        let pending = shared
            .cron
            .pending_cancels(shared.settings.cron_transfer_limit);
        for (id, incarnation) in pending {
            let settled = shared
                .cron
                .cancel_round(
                    shared.cron_placement.as_ref(),
                    shared.settings.control_timeout(),
                    id,
                    incarnation,
                )
                .await;
            let result = match settled {
                true if shared.cron.settle_cancel(id, incarnation).is_some() => {
                    CronCancelResult::RetrySettled
                }
                true => continue,
                false => CronCancelResult::RetryUnavailable,
            };
            shared.metrics.record_cron_cancel(result);
        }
    })
}
