use super::tombstone::TombstoneState;
use super::{
    CronAdmitReply, CronRecord, CronRecordState, CronRuntime, CronRuntimeState, CronTemplate,
    NewCronRecord, SEEN_LIMIT,
};
use crate::cron::protocol::{CronCancelReply, CronCancelRequest, CronCancelStart, CronInsert};
use crate::cron::CronScheduleId;
use crate::metrics::{CronCancelResult, TaskMetrics};
use crate::runtime::RuntimeShared;
use crate::{CronPlacement, TaskFuture};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

impl CronRuntime {
    /// 同 id 去重、代次比较与插入必须在同一个锁区间：本机 `schedule_cron`、
    /// 入站 `accept_cron_admit` 与入站取消会真正并行穿过这里。落不了地时
    /// `new` 随函数结束归还 schedule slot 与 payload lease。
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
        // 更高代次顶替一条仍然 active 的旧 record：只在本地停掉它，不扇出也不
        // 写 tombstone，否则本机会把「集群重建了这条 schedule」记成一次取消。
        if let Some(active) = &active {
            active.cancel();
        }
        state.tombstones.remove_settled(new.id);
        let record = build_record(new, incoming);
        state.schedules.insert(record.id, record.clone());
        CronInsert::Fresh(record)
    }

    /// 只读探测：resume fence 用它向对端确认某个代次还在不在，不落地任何状态。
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

    /// 取消发起前的本地判定：读代次、停本地 record、写 pending tombstone 三件事
    /// 必须在同一个锁区间里做完，中途被 `adopt_incarnation` 插进来就会出现
    /// 「本机 record 已停、却既不扇出也不留 pending」的黑洞。
    pub fn begin_cancel(
        &self,
        expected: &Arc<CronRecord>,
        metrics: &TaskMetrics,
    ) -> CronCancelStart {
        let id = expected.id;
        let mut state = self.lock();
        // 内容相同的新计划复用同一个 id：旧 handle 只能取消自己那一份 record。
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

    /// 一轮扇出全部确认之后把 tombstone 从 pending 转 passive。`Some` 表示这次
    /// 调用完成了转换，携带这一轮是否真的停掉过一条活 record。
    pub fn settle_cancel(&self, id: CronScheduleId, incarnation: u64) -> Option<bool> {
        self.lock().tombstones.settle(id, incarnation)
    }

    /// `KIND_TASK_CRON_CANCEL` 的落地：本地代次不高于来帧就停掉这条 record 并
    /// 留下 passive tombstone；本地代次更高说明这是一份迟到的旧取消，丢弃。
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
                return CronCancelReply::StaleIncarnation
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

    /// 一轮取消扇出是否 settle：必须全部成员都回了话（`unreachable == 0`），
    /// 且每个回话都解码成一个确定结论。任何一项不成立都当作没送到，tombstone
    /// 保持 pending 等下一轮；重试整个轮次是幂等的。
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
                .all(|reply| crate::codec::decode_bounded::<CronCancelReply>(reply).is_ok())
    }
}

/// 一条 id 上「已经被取消」的最高代次：被撤销但还没回收的 record 与 tombstone
/// 取大者。命中即抬 LRU，还在被集群引用的 tombstone 不该被淘汰。本机 admission
/// 永久失败不算：单机结论不能放大成全集群取消。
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
        metrics.record_tombstone_evicted(state == TombstoneState::Pending);
    }
}

fn build_record(new: NewCronRecord, incarnation: u64) -> Arc<CronRecord> {
    let published = new.incarnation.is_some();
    Arc::new(CronRecord {
        id: new.id,
        kind: new.kind,
        identity: new.identity,
        version: new.version,
        type_id: new.type_id,
        expression: new.expression,
        label: new.label,
        incarnation: AtomicU64::new(incarnation),
        suspect: AtomicBool::new(false),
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

/// 每个重宣告周期重跑一批还没 settle 的取消。发起方在扇出中途 crash 时，
/// 没有它这条 schedule 会在别的进程上一直跑下去。整个轮次幂等。
pub(in crate::runtime) fn retry_pending_cancels(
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
                    shared.settings.control_deadline(),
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
