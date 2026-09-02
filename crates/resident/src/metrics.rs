//! `kxed_resident_*` 计数器；`redirect_total` 与 `release_total` 是跨节点
//! phase（wire 路由）在这里获得的第一个真实自增点。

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

/// 冷激活准入被拒绝的原因；`not_registered`（wire 分发校验）与
/// `claim_timeout`（接管门控）留到各自的 slice 再补真实自增点。
#[derive(Clone, Copy)]
pub(crate) enum ActivateRejectReason {
    Capacity,
    Degraded,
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
    NotRegistered,
    Interrupted,
}

/// 邮箱投递失败的两种真实原因：容量满，或者 actor 已经退出。
#[derive(Clone, Copy)]
pub(crate) enum MailboxRejectReason {
    Full,
    Closed,
}

/// 跨节点 notify 在接收侧被丢弃的原因；`Relocated` 是「已转发一跳仍不是 owner」。
/// `pub` 只为满足 `NotifyOutcome` 的可见性约束，非业务 API。
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyDropReason {
    Relocated,
    Unavailable,
    Codec,
    Unregistered,
    Mailbox,
    ForwardFailed,
}

/// `service/inbound.rs::accept_release` 的唯一出口，四选一（设计 §5.3）。
#[derive(Clone, Copy)]
pub(crate) enum ReleaseOutcome {
    Released,
    Retained,
    Absent,
    Busy,
}

#[derive(Default)]
pub(crate) struct ResidentMetrics {
    activate: [AtomicU64; 4],
    activate_reject: [AtomicU64; 2],
    deactivate: [AtomicU64; 5],
    deactivate_forced: AtomicU64,
    call: [AtomicU64; 13],
    mailbox_reject: [AtomicU64; 2],
    mailbox_dropped: AtomicU64,
    notify_forwarded: AtomicU64,
    notify_dropped: [AtomicU64; 6],
    superseded: AtomicU64,
    redirect: AtomicU64,
    release: [AtomicU64; 4],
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

    pub fn record_notify_forwarded(&self) {
        self.notify_forwarded.fetch_add(1, Ordering::Relaxed);
    }

    /// 接收侧无法把一条 notify 交给本机 actor 时的唯一自增点：notify 是
    /// at-most-once，这里是它「丢了」的全部可观测证据。
    pub fn record_notify_dropped(&self, reason: NotifyDropReason) {
        self.notify_dropped[render::notify_drop_index(reason)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_superseded(&self) {
        self.superseded.fetch_add(1, Ordering::Relaxed);
    }

    /// `ResidentRef::call` 收到 `NotOwner` 或传输层拒绝、准备按新视图重新
    /// `route` 时的唯一自增点；`Timeout` 与到达重定向上限都不会走到这里。
    pub fn record_redirect(&self) {
        self.redirect.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_release(&self, outcome: ReleaseOutcome) {
        self.release[render::release_index(outcome)].fetch_add(1, Ordering::Relaxed);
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
            activate_reject_degraded: self.activate_reject
                [render::activate_reject_index(ActivateRejectReason::Degraded)]
            .load(Ordering::Relaxed),
            deactivate_idle: self.deactivate[render::deactivate_index(DeactivateReason::Idle)]
                .load(Ordering::Relaxed),
            deactivate_relocated: self.deactivate
                [render::deactivate_index(DeactivateReason::Relocated)]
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
            call_interrupted: self.call[render::call_index(CallOutcome::Interrupted)]
                .load(Ordering::Relaxed),
            call_not_registered: self.call[render::call_index(CallOutcome::NotRegistered)]
                .load(Ordering::Relaxed),
            mailbox_reject_full: self.mailbox_reject
                [render::mailbox_reject_index(MailboxRejectReason::Full)]
            .load(Ordering::Relaxed),
            mailbox_dropped: self.mailbox_dropped.load(Ordering::Relaxed),
            notify_forwarded: self.notify_forwarded.load(Ordering::Relaxed),
            notify_dropped_relocated: self.notify_dropped
                [render::notify_drop_index(NotifyDropReason::Relocated)]
            .load(Ordering::Relaxed),
            notify_dropped_forward_failed: self.notify_dropped
                [render::notify_drop_index(NotifyDropReason::ForwardFailed)]
            .load(Ordering::Relaxed),
            notify_dropped_total: self
                .notify_dropped
                .iter()
                .map(|slot| slot.load(Ordering::Relaxed))
                .sum(),
            superseded_total: self.superseded.load(Ordering::Relaxed),
            redirect_total: self.redirect.load(Ordering::Relaxed),
            release_released: self.release[render::release_index(ReleaseOutcome::Released)]
                .load(Ordering::Relaxed),
            release_retained: self.release[render::release_index(ReleaseOutcome::Retained)]
                .load(Ordering::Relaxed),
            release_absent: self.release[render::release_index(ReleaseOutcome::Absent)]
                .load(Ordering::Relaxed),
            release_busy: self.release[render::release_index(ReleaseOutcome::Busy)]
                .load(Ordering::Relaxed),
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
    pub activate_reject_degraded: u64,
    pub deactivate_idle: u64,
    pub deactivate_relocated: u64,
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
    pub call_interrupted: u64,
    pub call_not_registered: u64,
    pub mailbox_reject_full: u64,
    pub mailbox_dropped: u64,
    pub notify_forwarded: u64,
    pub notify_dropped_relocated: u64,
    pub notify_dropped_forward_failed: u64,
    pub notify_dropped_total: u64,
    pub superseded_total: u64,
    pub redirect_total: u64,
    pub release_released: u64,
    pub release_retained: u64,
    pub release_absent: u64,
    pub release_busy: u64,
}
