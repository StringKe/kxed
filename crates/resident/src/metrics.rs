//! `kxed_resident_*` 计数器。设计 §9.1 里只属于跨节点阶段的标签（wire
//! `scope`、`redirect_total`、`release_total` 等）本 slice 没有真实自增
//! 点，按证据规则不提前声明，留到跨节点 phase 补齐（参见 crate 文档）。

use crate::DeactivateReason;
use std::sync::atomic::{AtomicU64, Ordering};

mod render;

/// activate 的四条真实出口：成功、业务错误、handler panic、超时。
#[derive(Clone, Copy)]
pub(crate) enum ActivateOutcome {
    Ok,
    Business,
    Panic,
    Timeout,
}

/// 冷激活准入被拒绝的原因；本 slice 只有容量耗尽这一条真实路径。
#[derive(Clone, Copy)]
pub(crate) enum ActivateRejectReason {
    Capacity,
}

/// `ResidentRef::call_until` 的唯一出口，按最终返回值分支记录，metrics 与
/// 调用方看到的错误分类是同一份判定，不会出现"指标说 ok 但调用方看到错误"。
#[derive(Clone, Copy)]
pub(crate) enum CallOutcome {
    Ok,
    Business,
    Activate,
    Unavailable,
    Busy,
    Timeout,
    TooLarge,
    Codec,
    Superseded,
    Closed,
    Panic,
}

/// 邮箱投递失败的两种真实原因：容量满，或者 actor 已经退出。
#[derive(Clone, Copy)]
pub(crate) enum MailboxRejectReason {
    Full,
    Closed,
}

#[derive(Default)]
pub(crate) struct ResidentMetrics {
    activate: [AtomicU64; 4],
    activate_reject: [AtomicU64; 1],
    deactivate: [AtomicU64; 5],
    deactivate_forced: AtomicU64,
    call: [AtomicU64; 11],
    mailbox_reject: [AtomicU64; 2],
    mailbox_dropped: AtomicU64,
    superseded: AtomicU64,
}

impl ResidentMetrics {
    pub fn record_activate(&self, outcome: ActivateOutcome) {
        self.activate[render::activate_index(outcome)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_activate_reject(&self, reason: ActivateRejectReason) {
        self.activate_reject[render::activate_reject_index(reason)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_deactivate(&self, reason: DeactivateReason) {
        self.deactivate[render::deactivate_index(reason)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_deactivate_forced(&self) {
        self.deactivate_forced.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_call(&self, outcome: CallOutcome) {
        self.call[render::call_index(outcome)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_mailbox_reject(&self, reason: MailboxRejectReason) {
        self.mailbox_reject[render::mailbox_reject_index(reason)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_mailbox_dropped(&self) {
        self.mailbox_dropped.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_superseded(&self) {
        self.superseded.fetch_add(1, Ordering::Relaxed);
    }

    pub fn snapshot(&self, active: usize, instances_limit: usize) -> ResidentMetricsSnapshot {
        ResidentMetricsSnapshot {
            active,
            instances_limit,
            activate_ok: self.activate[render::activate_index(ActivateOutcome::Ok)]
                .load(Ordering::Relaxed),
            activate_business: self.activate[render::activate_index(ActivateOutcome::Business)]
                .load(Ordering::Relaxed),
            activate_panic: self.activate[render::activate_index(ActivateOutcome::Panic)]
                .load(Ordering::Relaxed),
            activate_timeout: self.activate[render::activate_index(ActivateOutcome::Timeout)]
                .load(Ordering::Relaxed),
            activate_reject_capacity: self.activate_reject
                [render::activate_reject_index(ActivateRejectReason::Capacity)]
            .load(Ordering::Relaxed),
            deactivate_idle: self.deactivate[render::deactivate_index(DeactivateReason::Idle)]
                .load(Ordering::Relaxed),
            deactivate_stopped: self.deactivate
                [render::deactivate_index(DeactivateReason::Stopped)]
            .load(Ordering::Relaxed),
            deactivate_shutdown: self.deactivate
                [render::deactivate_index(DeactivateReason::Shutdown)]
            .load(Ordering::Relaxed),
            deactivate_superseded: self.deactivate
                [render::deactivate_index(DeactivateReason::Superseded)]
            .load(Ordering::Relaxed),
            deactivate_forced: self.deactivate_forced.load(Ordering::Relaxed),
            call_ok: self.call[render::call_index(CallOutcome::Ok)].load(Ordering::Relaxed),
            call_unavailable: self.call[render::call_index(CallOutcome::Unavailable)]
                .load(Ordering::Relaxed),
            call_busy: self.call[render::call_index(CallOutcome::Busy)].load(Ordering::Relaxed),
            call_too_large: self.call[render::call_index(CallOutcome::TooLarge)]
                .load(Ordering::Relaxed),
            call_superseded: self.call[render::call_index(CallOutcome::Superseded)]
                .load(Ordering::Relaxed),
            call_panic: self.call[render::call_index(CallOutcome::Panic)].load(Ordering::Relaxed),
            mailbox_reject_full: self.mailbox_reject
                [render::mailbox_reject_index(MailboxRejectReason::Full)]
            .load(Ordering::Relaxed),
            mailbox_dropped: self.mailbox_dropped.load(Ordering::Relaxed),
            superseded_total: self.superseded.load(Ordering::Relaxed),
        }
    }
}

/// 供测试与 host 做值断言的指标快照；字段是 `render_metrics()` 文本里同一
/// 份原子计数的类型化视图，不是另一份影子状态。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResidentMetricsSnapshot {
    pub active: usize,
    pub instances_limit: usize,
    pub activate_ok: u64,
    pub activate_business: u64,
    pub activate_panic: u64,
    pub activate_timeout: u64,
    pub activate_reject_capacity: u64,
    pub deactivate_idle: u64,
    pub deactivate_stopped: u64,
    pub deactivate_shutdown: u64,
    pub deactivate_superseded: u64,
    pub deactivate_forced: u64,
    pub call_ok: u64,
    pub call_unavailable: u64,
    pub call_busy: u64,
    pub call_too_large: u64,
    pub call_superseded: u64,
    pub call_panic: u64,
    pub mailbox_reject_full: u64,
    pub mailbox_dropped: u64,
    pub superseded_total: u64,
}
