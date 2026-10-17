//! 类型化指标快照：与 `render.rs` 的 Prometheus 文本读同一份原子计数，供测试
//! 与 host 做值断言，不是另一份影子状态。

use super::{
    render, ActivateOutcome, ActivateRejectReason, CallOutcome, HandleOutcome, HandleSource,
    MailboxRejectReason, NotifyDropReason, ReleaseOutcome, ResidentMetrics,
};
use crate::DeactivateReason;
use std::sync::atomic::Ordering;

impl ResidentMetrics {
    pub fn snapshot(
        &self,
        instances: usize,
        instance_limit: usize,
        mailbox_depth: usize,
        mailbox_bytes: usize,
    ) -> ResidentMetricsSnapshot {
        let handle = |source, outcome| {
            self.handle[render::handle_source_index(source)][render::handle_outcome_index(outcome)]
                .load(Ordering::Relaxed)
        };
        let call_clock = &self.handle_clock[render::handle_source_index(HandleSource::Call)];
        let notify_clock = &self.handle_clock[render::handle_source_index(HandleSource::Notify)];
        ResidentMetricsSnapshot {
            instances,
            instance_limit,
            mailbox_depth,
            mailbox_bytes,
            activate_ok: self.activate[render::activate_index(ActivateOutcome::Ok)]
                .load(Ordering::Relaxed),
            activate_business: self.activate[render::activate_index(ActivateOutcome::Business)]
                .load(Ordering::Relaxed),
            activate_panic: self.activate[render::activate_index(ActivateOutcome::Panic)]
                .load(Ordering::Relaxed),
            activate_timeout: self.activate[render::activate_index(ActivateOutcome::Timeout)]
                .load(Ordering::Relaxed),
            activate_interrupted: self.activate
                [render::activate_index(ActivateOutcome::Interrupted)]
            .load(Ordering::Relaxed),
            activate_reject_capacity: self.activate_reject
                [render::activate_reject_index(ActivateRejectReason::Capacity)]
            .load(Ordering::Relaxed),
            activate_reject_degraded: self.activate_reject
                [render::activate_reject_index(ActivateRejectReason::Degraded)]
            .load(Ordering::Relaxed),
            activate_reject_stale: self.activate_reject
                [render::activate_reject_index(ActivateRejectReason::Stale)]
            .load(Ordering::Relaxed),
            activate_reject_draining: self.activate_reject
                [render::activate_reject_index(ActivateRejectReason::Draining)]
            .load(Ordering::Relaxed),
            activate_reject_lease_expired: self.activate_reject
                [render::activate_reject_index(ActivateRejectReason::LeaseExpired)]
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
            deactivate_interrupted: self.deactivate
                [render::deactivate_index(DeactivateReason::Interrupted)]
            .load(Ordering::Relaxed),
            deactivate_forced: self.deactivate_forced.load(Ordering::Relaxed),
            deactivate_panic: self.deactivate_panic.load(Ordering::Relaxed),
            call_ok: self.call[render::call_index(CallOutcome::Ok)].load(Ordering::Relaxed),
            call_unavailable: self.call[render::call_index(CallOutcome::Unavailable)]
                .load(Ordering::Relaxed),
            call_busy: self.call[render::call_index(CallOutcome::Busy)].load(Ordering::Relaxed),
            call_too_large: self.call[render::call_index(CallOutcome::TooLarge)]
                .load(Ordering::Relaxed),
            call_reply_undeliverable: self.call
                [render::call_index(CallOutcome::ReplyUndeliverable)]
            .load(Ordering::Relaxed),
            call_superseded: self.call[render::call_index(CallOutcome::Superseded)]
                .load(Ordering::Relaxed),
            call_panic: self.call[render::call_index(CallOutcome::Panic)].load(Ordering::Relaxed),
            call_interrupted: self.call[render::call_index(CallOutcome::Interrupted)]
                .load(Ordering::Relaxed),
            call_not_registered: self.call[render::call_index(CallOutcome::NotRegistered)]
                .load(Ordering::Relaxed),
            handle_call_ok: handle(HandleSource::Call, HandleOutcome::Ok),
            handle_call_business: handle(HandleSource::Call, HandleOutcome::Business),
            handle_call_timeout: handle(HandleSource::Call, HandleOutcome::Timeout),
            handle_call_panic: handle(HandleSource::Call, HandleOutcome::Panic),
            handle_call_too_large: handle(HandleSource::Call, HandleOutcome::TooLarge),
            handle_notify_ok: handle(HandleSource::Notify, HandleOutcome::Ok),
            handle_notify_business: handle(HandleSource::Notify, HandleOutcome::Business),
            handle_notify_timeout: handle(HandleSource::Notify, HandleOutcome::Timeout),
            handle_notify_panic: handle(HandleSource::Notify, HandleOutcome::Panic),
            mailbox_reject_full: self.mailbox_reject
                [render::mailbox_reject_index(MailboxRejectReason::Full)]
            .load(Ordering::Relaxed),
            mailbox_reject_bytes: self.mailbox_reject
                [render::mailbox_reject_index(MailboxRejectReason::Bytes)]
            .load(Ordering::Relaxed),
            mailbox_reject_remote_calls: self.mailbox_reject
                [render::mailbox_reject_index(MailboxRejectReason::RemoteCalls)]
            .load(Ordering::Relaxed),
            mailbox_dropped: self.mailbox_dropped.load(Ordering::Relaxed),
            notify_forwarded: self.notify_forwarded.load(Ordering::Relaxed),
            notify_dropped_relocated: self.notify_dropped
                [render::notify_drop_index(NotifyDropReason::Relocated)]
            .load(Ordering::Relaxed),
            notify_dropped_forward_failed: self.notify_dropped
                [render::notify_drop_index(NotifyDropReason::ForwardFailed)]
            .load(Ordering::Relaxed),
            notify_dropped_capacity: self.notify_dropped
                [render::notify_drop_index(NotifyDropReason::Capacity)]
            .load(Ordering::Relaxed),
            notify_dropped_bootstrapping: self.notify_dropped
                [render::notify_drop_index(NotifyDropReason::Bootstrapping)]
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
            call_from_event_total: self.call_from_event.load(Ordering::Relaxed),
            call_retried_total: self.call_retried.load(Ordering::Relaxed),
            call_abandoned_total: self.call_abandoned.load(Ordering::Relaxed),
            tick_total: self.tick.load(Ordering::Relaxed),
            tick_error_total: self.tick_error.load(Ordering::Relaxed),
            tick_in_flight: self.tick_clock.inflight(),
            tick_nanos_total: self.tick_clock.nanos(),
            activate_in_flight: self.activate_clock.inflight(),
            activate_nanos_total: self.activate_clock.nanos(),
            handle_call_in_flight: call_clock.inflight(),
            handle_call_nanos_total: call_clock.nanos(),
            handle_notify_in_flight: notify_clock.inflight(),
            handle_notify_nanos_total: notify_clock.nanos(),
            deactivate_in_flight: self.deactivate_clock.inflight(),
            deactivate_nanos_total: self.deactivate_clock.nanos(),
        }
    }
}

/// 供测试与 host 做值断言的指标快照；字段是 `render_metrics()` 文本里同一
/// 份原子计数的类型化视图，不是另一份影子状态。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResidentMetricsSnapshot {
    pub instances: usize,
    pub instance_limit: usize,
    pub mailbox_depth: usize,
    pub mailbox_bytes: usize,
    pub activate_ok: u64,
    pub activate_business: u64,
    pub activate_panic: u64,
    pub activate_timeout: u64,
    pub activate_interrupted: u64,
    pub activate_reject_capacity: u64,
    pub activate_reject_degraded: u64,
    pub activate_reject_stale: u64,
    pub activate_reject_draining: u64,
    pub activate_reject_lease_expired: u64,
    pub deactivate_idle: u64,
    pub deactivate_relocated: u64,
    pub deactivate_stopped: u64,
    pub deactivate_shutdown: u64,
    pub deactivate_superseded: u64,
    pub deactivate_interrupted: u64,
    pub deactivate_forced: u64,
    pub deactivate_panic: u64,
    pub call_ok: u64,
    pub call_unavailable: u64,
    pub call_busy: u64,
    pub call_too_large: u64,
    pub call_reply_undeliverable: u64,
    pub call_superseded: u64,
    pub call_panic: u64,
    pub call_interrupted: u64,
    pub call_not_registered: u64,
    pub handle_call_ok: u64,
    pub handle_call_business: u64,
    pub handle_call_timeout: u64,
    pub handle_call_panic: u64,
    pub handle_call_too_large: u64,
    pub handle_notify_ok: u64,
    pub handle_notify_business: u64,
    pub handle_notify_timeout: u64,
    pub handle_notify_panic: u64,
    pub mailbox_reject_full: u64,
    pub mailbox_reject_bytes: u64,
    pub mailbox_reject_remote_calls: u64,
    pub mailbox_dropped: u64,
    pub notify_forwarded: u64,
    pub notify_dropped_relocated: u64,
    pub notify_dropped_forward_failed: u64,
    pub notify_dropped_capacity: u64,
    pub notify_dropped_bootstrapping: u64,
    pub notify_dropped_total: u64,
    pub superseded_total: u64,
    pub redirect_total: u64,
    pub release_released: u64,
    pub release_retained: u64,
    pub release_absent: u64,
    pub release_busy: u64,
    pub call_from_event_total: u64,
    pub call_retried_total: u64,
    pub call_abandoned_total: u64,
    pub tick_total: u64,
    pub tick_error_total: u64,
    pub tick_in_flight: u64,
    pub tick_nanos_total: u64,
    pub activate_in_flight: u64,
    pub activate_nanos_total: u64,
    pub handle_call_in_flight: u64,
    pub handle_call_nanos_total: u64,
    pub handle_notify_in_flight: u64,
    pub handle_notify_nanos_total: u64,
    pub deactivate_in_flight: u64,
    pub deactivate_nanos_total: u64,
}
