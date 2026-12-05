//! `kxed_resident_*` Prometheus 文本导出。

use super::clock::{write_clock, write_labeled_clocks};
use super::help::write_header;
use super::{
    ActivateOutcome, ActivateRejectReason, CallOutcome, HandleOutcome, HandleSource,
    MailboxRejectReason, NotifyDropReason, ReleaseOutcome, ResidentMetrics,
};
use crate::resident::DeactivateReason;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

const ACTIVATE_OUTCOMES: [&str; 5] = ["ok", "business", "panic", "timeout", "interrupted"];
const ACTIVATE_REJECT_REASONS: [&str; 5] =
    ["capacity", "degraded", "stale", "draining", "lease_expired"];
const DEACTIVATE_REASONS: [&str; 6] = [
    "idle",
    "relocated",
    "stopped",
    "shutdown",
    "superseded",
    "interrupted",
];
const CALL_OUTCOMES: [&str; 15] = [
    "ok",
    "business",
    "activate",
    "unavailable",
    "busy",
    "timeout",
    "too_large",
    "codec",
    "superseded",
    "closed",
    "panic",
    "not_registered",
    "interrupted",
    "reply_undeliverable",
    "invalid_id",
];
const HANDLE_SOURCES: [&str; 2] = ["call", "notify"];
const HANDLE_OUTCOMES: [&str; 6] = ["ok", "business", "timeout", "panic", "too_large", "codec"];
const MAILBOX_REJECT_REASONS: [&str; 4] = ["full", "closed", "bytes", "remote_calls"];
const NOTIFY_DROP_REASONS: [&str; 8] = [
    "relocated",
    "unavailable",
    "codec",
    "unregistered",
    "mailbox",
    "forward_failed",
    "capacity",
    "bootstrapping",
];
const RELEASE_OUTCOMES: [&str; 4] = ["released", "retained", "absent", "busy"];

impl ResidentMetrics {
    pub fn render(
        &self,
        instances: usize,
        instance_limit: usize,
        mailbox_depth: usize,
        mailbox_bytes: usize,
    ) -> String {
        let mut output = String::new();
        write_gauge_usize(&mut output, "kxed_resident_instances", instances);
        write_gauge_usize(&mut output, "kxed_resident_mailbox_depth", mailbox_depth);
        write_gauge_usize(&mut output, "kxed_resident_mailbox_bytes", mailbox_bytes);
        write_gauge_usize(&mut output, "kxed_resident_instance_limit", instance_limit);
        write_single_labeled(
            &mut output,
            "kxed_resident_activate_total",
            "outcome",
            &ACTIVATE_OUTCOMES,
            &self.activate,
        );
        write_single_labeled(
            &mut output,
            "kxed_resident_activate_reject_total",
            "reason",
            &ACTIVATE_REJECT_REASONS,
            &self.activate_reject,
        );
        write_single_labeled(
            &mut output,
            "kxed_resident_deactivate_total",
            "reason",
            &DEACTIVATE_REASONS,
            &self.deactivate,
        );
        write_counter(
            &mut output,
            "kxed_resident_deactivate_force_total",
            self.deactivate_force.load(Ordering::Relaxed),
        );
        write_counter(
            &mut output,
            "kxed_resident_deactivate_panic_total",
            self.deactivate_panic.load(Ordering::Relaxed),
        );
        write_single_labeled(
            &mut output,
            "kxed_resident_call_total",
            "outcome",
            &CALL_OUTCOMES,
            &self.call,
        );
        write_handle(&mut output, &self.handle);
        write_single_labeled(
            &mut output,
            "kxed_resident_mailbox_reject_total",
            "reason",
            &MAILBOX_REJECT_REASONS,
            &self.mailbox_reject,
        );
        write_counter(
            &mut output,
            "kxed_resident_mailbox_drop_total",
            self.mailbox_drop.load(Ordering::Relaxed),
        );
        write_counter(
            &mut output,
            "kxed_resident_notify_forward_total",
            self.notify_forward.load(Ordering::Relaxed),
        );
        write_single_labeled(
            &mut output,
            "kxed_resident_notify_drop_total",
            "reason",
            &NOTIFY_DROP_REASONS,
            &self.notify_drop,
        );
        write_counter(
            &mut output,
            "kxed_resident_supersede_total",
            self.supersede.load(Ordering::Relaxed),
        );
        write_counter(
            &mut output,
            "kxed_resident_redirect_total",
            self.redirect.load(Ordering::Relaxed),
        );
        write_single_labeled(
            &mut output,
            "kxed_resident_release_total",
            "outcome",
            &RELEASE_OUTCOMES,
            &self.release,
        );
        write_counter(
            &mut output,
            "kxed_resident_call_from_event_total",
            self.call_from_event.load(Ordering::Relaxed),
        );
        write_counter(
            &mut output,
            "kxed_resident_call_retry_total",
            self.call_retry.load(Ordering::Relaxed),
        );
        write_counter(
            &mut output,
            "kxed_resident_call_abandon_total",
            self.call_abandon.load(Ordering::Relaxed),
        );
        write_counter(
            &mut output,
            "kxed_resident_tick_total",
            self.tick.load(Ordering::Relaxed),
        );
        write_counter(
            &mut output,
            "kxed_resident_tick_error_total",
            self.tick_error.load(Ordering::Relaxed),
        );
        write_clock(&mut output, "kxed_resident_tick", &self.tick_clock);
        write_clock(&mut output, "kxed_resident_activate", &self.activate_clock);
        write_labeled_clocks(
            &mut output,
            "kxed_resident_handle",
            "source",
            &HANDLE_SOURCES,
            &self.handle_clock,
        );
        write_clock(
            &mut output,
            "kxed_resident_deactivate",
            &self.deactivate_clock,
        );
        output
    }
}

pub(super) fn activate_index(outcome: ActivateOutcome) -> usize {
    match outcome {
        ActivateOutcome::Ok => 0,
        ActivateOutcome::Business => 1,
        ActivateOutcome::Panic => 2,
        ActivateOutcome::Timeout => 3,
        ActivateOutcome::Interrupted => 4,
    }
}

pub(super) fn activate_reject_index(reason: ActivateRejectReason) -> usize {
    match reason {
        ActivateRejectReason::Capacity => 0,
        ActivateRejectReason::Degraded => 1,
        ActivateRejectReason::Stale => 2,
        ActivateRejectReason::Draining => 3,
        ActivateRejectReason::LeaseExpired => 4,
    }
}

pub(super) fn deactivate_index(reason: DeactivateReason) -> usize {
    match reason {
        DeactivateReason::Idle => 0,
        DeactivateReason::Relocated => 1,
        DeactivateReason::Stopped => 2,
        DeactivateReason::Shutdown => 3,
        DeactivateReason::Superseded => 4,
        DeactivateReason::Interrupted => 5,
    }
}

pub(super) fn call_index(outcome: CallOutcome) -> usize {
    match outcome {
        CallOutcome::Ok => 0,
        CallOutcome::Business => 1,
        CallOutcome::Activate => 2,
        CallOutcome::Unavailable => 3,
        CallOutcome::Busy => 4,
        CallOutcome::Timeout => 5,
        CallOutcome::TooLarge => 6,
        CallOutcome::Codec => 7,
        CallOutcome::Superseded => 8,
        CallOutcome::Closed => 9,
        CallOutcome::Panic => 10,
        CallOutcome::NotRegistered => 11,
        CallOutcome::Interrupted => 12,
        CallOutcome::ReplyUndeliverable => 13,
        CallOutcome::InvalidId => 14,
    }
}

pub(super) fn handle_source_index(source: HandleSource) -> usize {
    match source {
        HandleSource::Call => 0,
        HandleSource::Notify => 1,
    }
}

pub(super) fn handle_outcome_index(outcome: HandleOutcome) -> usize {
    match outcome {
        HandleOutcome::Ok => 0,
        HandleOutcome::Business => 1,
        HandleOutcome::Timeout => 2,
        HandleOutcome::Panic => 3,
        HandleOutcome::TooLarge => 4,
        HandleOutcome::Codec => 5,
    }
}

pub(super) fn notify_drop_index(reason: NotifyDropReason) -> usize {
    match reason {
        NotifyDropReason::Relocated => 0,
        NotifyDropReason::Unavailable => 1,
        NotifyDropReason::Codec => 2,
        NotifyDropReason::Unregistered => 3,
        NotifyDropReason::Mailbox => 4,
        NotifyDropReason::ForwardFailed => 5,
        NotifyDropReason::Capacity => 6,
        NotifyDropReason::Bootstrapping => 7,
    }
}

pub(super) fn mailbox_reject_index(reason: MailboxRejectReason) -> usize {
    match reason {
        MailboxRejectReason::Full => 0,
        MailboxRejectReason::Closed => 1,
        MailboxRejectReason::Bytes => 2,
        MailboxRejectReason::RemoteCalls => 3,
    }
}

pub(super) fn release_index(outcome: ReleaseOutcome) -> usize {
    match outcome {
        ReleaseOutcome::Released => 0,
        ReleaseOutcome::Retained => 1,
        ReleaseOutcome::Absent => 2,
        ReleaseOutcome::Busy => 3,
    }
}

fn write_gauge_usize(output: &mut String, name: &str, value: usize) {
    write_gauge(output, name, value as u64);
}

pub(crate) fn write_gauge(output: &mut String, name: &str, value: u64) {
    write_header(output, name, "gauge");
    let _ = writeln!(output, "{name} {value}");
}

pub(crate) fn write_counter(output: &mut String, name: &str, value: u64) {
    write_header(output, name, "counter");
    let _ = writeln!(output, "{name} {value}");
}

fn write_handle(output: &mut String, slots: &[[AtomicU64; 6]; 2]) {
    let name = "kxed_resident_handle_total";
    write_header(output, name, "counter");
    for (source, row) in HANDLE_SOURCES.iter().zip(slots) {
        for (outcome, slot) in HANDLE_OUTCOMES.iter().zip(row) {
            let value = slot.load(Ordering::Relaxed);
            let _ = writeln!(
                output,
                "{name}{{source=\"{source}\",outcome=\"{outcome}\"}} {value}"
            );
        }
    }
}

pub(crate) fn write_single_labeled(
    output: &mut String,
    name: &str,
    label: &str,
    values: &[&str],
    slots: &[AtomicU64],
) {
    write_header(output, name, "counter");
    for (index, value_name) in values.iter().enumerate() {
        let value = slots[index].load(Ordering::Relaxed);
        let _ = writeln!(output, "{name}{{{label}=\"{value_name}\"}} {value}");
    }
}
