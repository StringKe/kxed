use super::{
    AttemptOutcome, CronOccurrenceOutcome, RemoteExecuteOutcome, ResultReadOutcome,
    SeenTransferOutcome, TaskGaugeSnapshot, TaskMetrics,
};
use crate::storage::TaskStoreError;
use crate::{TaskMode, TaskOrigin, TaskStatus, TaskSubmitError};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

const MODES: [&str; 3] = ["normal", "map", "map_reduce"];
const TRIGGERS: [&str; 4] = ["now", "at", "after", "cron"];
const TERMINALS: [&str; 5] = [
    "succeeded",
    "failed",
    "cancelled",
    "deadline_exceeded",
    "lost",
];
const REJECT_REASONS: [&str; 12] = [
    "closed",
    "forbidden",
    "cancelled",
    "no_executor",
    "too_large",
    "invalid_trigger",
    "invalid_options",
    "idempotency",
    "timeout",
    "serialization",
    "storage",
    "overload",
];
const ATTEMPTS: [&str; 6] = ["success", "business", "panic", "codec", "timeout", "lost"];
const IGNORED: [&str; 3] = ["stale", "duplicate", "generation"];
const ROUTES: [&str; 2] = ["local", "remote"];
const CANCELS: [&str; 2] = ["cancelled", "too_late"];
const READS: [&str; 4] = ["ok", "expired", "mismatch", "not_found"];
const OCCURRENCES: [&str; 4] = ["accepted", "skipped", "cancelled", "deferred"];
const SEEN_TRANSFERS: [&str; 4] = ["applied", "stale", "unknown", "failed"];
const HANDOFFS: [&str; 2] = ["released", "exhausted"];
const REMOTE_OUTCOMES: [&str; 6] = [
    "executed",
    "fallback",
    "indeterminate",
    "panic",
    "no_executor",
    "affinity_unavailable",
];

/// Prometheus 文本渲染：与计数记录方法分开维护，因为渲染只读取原子计数，
/// 不参与任何写路径的并发语义。
impl TaskMetrics {
    pub fn render_idle() -> String {
        Self::default().render(TaskGaugeSnapshot::default())
    }

    pub fn render(&self, gauges: TaskGaugeSnapshot) -> String {
        let mut output = String::new();
        self.storage.render(&mut output);
        self.graph.render(&mut output);
        self.panics.render(&mut output);
        self.control.render(&mut output);
        write_gauge(&mut output, "kxed_task_ready_items", gauges.ready_items);
        write_gauge(&mut output, "kxed_task_ready_bytes", gauges.ready_bytes);
        write_gauge(
            &mut output,
            "kxed_task_scheduled_items",
            gauges.scheduled_items,
        );
        write_gauge(
            &mut output,
            "kxed_task_scheduled_bytes",
            gauges.scheduled_bytes,
        );
        write_gauge(&mut output, "kxed_task_running", gauges.running);
        write_gauge(&mut output, "kxed_task_roots", gauges.roots);
        write_gauge(&mut output, "kxed_task_children", gauges.children);
        write_gauge(&mut output, "kxed_task_results_items", gauges.results_items);
        write_gauge(&mut output, "kxed_task_results_bytes", gauges.results_bytes);
        write_gauge(
            &mut output,
            "kxed_task_result_reserved_bytes",
            gauges.result_reserved_bytes,
        );
        write_gauge(
            &mut output,
            "kxed_task_cron_schedules",
            gauges.cron_schedules,
        );
        write_gauge(
            &mut output,
            "kxed_task_cron_occurrences",
            gauges.cron_occurrences,
        );
        write_labeled(
            &mut output,
            "kxed_task_started_total",
            "mode",
            &MODES,
            "trigger",
            &TRIGGERS,
            &self.started,
        );
        write_labeled(
            &mut output,
            "kxed_task_terminal_total",
            "mode",
            &MODES,
            "status",
            &TERMINALS,
            &self.terminal,
        );
        write_single_labeled(
            &mut output,
            "kxed_task_reject_total",
            "scope=\"admission\",reason",
            &REJECT_REASONS,
            &self.reject,
        );
        write_single_labeled(
            &mut output,
            "kxed_task_attempt_total",
            "outcome",
            &ATTEMPTS,
            &self.attempt,
        );
        write_single_labeled(
            &mut output,
            "kxed_task_settlement_ignored_total",
            "reason",
            &IGNORED,
            &self.ignored,
        );
        write_single_labeled(
            &mut output,
            "kxed_task_route_total",
            "scope",
            &ROUTES,
            &self.route,
        );
        write_single_labeled(
            &mut output,
            "kxed_task_cancel_total",
            "outcome",
            &CANCELS,
            &self.cancel,
        );
        write_single_labeled(
            &mut output,
            "kxed_task_result_read_total",
            "outcome",
            &READS,
            &self.read,
        );
        write_single_labeled(
            &mut output,
            "kxed_task_cron_occurrence_total",
            "outcome",
            &OCCURRENCES,
            &self.occurrence,
        );
        write_single_labeled(
            &mut output,
            "kxed_task_remote_execute_total",
            "outcome",
            &REMOTE_OUTCOMES,
            &self.remote,
        );
        write_single_labeled(
            &mut output,
            "kxed_task_handoff_total",
            "outcome",
            &HANDOFFS,
            &self.handoff,
        );
        write_single_labeled(
            &mut output,
            "kxed_task_cron_seen_transfer_total",
            "outcome",
            &SEEN_TRANSFERS,
            &self.seen_transfer,
        );
        self.cron_control.render(&mut output);
        let _ = writeln!(output, "# TYPE kxed_task_cron_migration_total counter");
        let _ = writeln!(
            output,
            "kxed_task_cron_migration_total {}",
            self.migration.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            output,
            "# TYPE kxed_task_cron_placement_unavailable_total counter"
        );
        let _ = writeln!(
            output,
            "kxed_task_cron_placement_unavailable_total {}",
            self.placement_unavailable.load(Ordering::Relaxed)
        );
        let _ = writeln!(output, "# TYPE kxed_task_duration_seconds_total counter");
        let _ = writeln!(
            output,
            "kxed_task_duration_seconds_total {}",
            self.duration_nanos.load(Ordering::Relaxed) as f64 / 1e9
        );
        output
    }
}

pub(super) fn started_index(mode: TaskMode, origin: &TaskOrigin) -> usize {
    mode_index(mode) * TRIGGERS.len() + origin_index(origin)
}

pub(super) fn terminal_index(mode: TaskMode, status: TaskStatus) -> Option<usize> {
    let status = match status {
        TaskStatus::Succeeded => 0,
        TaskStatus::Failed => 1,
        TaskStatus::Cancelled => 2,
        TaskStatus::DeadlineExceeded => 3,
        TaskStatus::Lost => 4,
        _ => return None,
    };
    Some(mode_index(mode) * TERMINALS.len() + status)
}

pub(super) fn reject_index(error: &TaskSubmitError) -> usize {
    match error {
        TaskSubmitError::Closed => 0,
        TaskSubmitError::ForbiddenOrigin => 1,
        TaskSubmitError::CancelledBeforeAdmission => 2,
        TaskSubmitError::NoExecutor => 3,
        TaskSubmitError::TooLarge => 4,
        TaskSubmitError::InvalidTrigger(_) => 5,
        TaskSubmitError::InvalidOptions(_) => 6,
        TaskSubmitError::IdempotencyConflict => 7,
        TaskSubmitError::AdmissionTimeout => 8,
        TaskSubmitError::Serialization => 9,
        TaskSubmitError::Storage(TaskStoreError::Overloaded) => 11,
        TaskSubmitError::Storage(_) => 10,
    }
}

pub(super) fn occurrence_index(outcome: CronOccurrenceOutcome) -> usize {
    match outcome {
        CronOccurrenceOutcome::Accepted => 0,
        CronOccurrenceOutcome::Skipped => 1,
        CronOccurrenceOutcome::Cancelled => 2,
        CronOccurrenceOutcome::Deferred => 3,
    }
}

pub(super) fn attempt_index(outcome: AttemptOutcome) -> usize {
    match outcome {
        AttemptOutcome::Success => 0,
        AttemptOutcome::Business => 1,
        AttemptOutcome::Panic => 2,
        AttemptOutcome::Codec => 3,
        AttemptOutcome::Timeout => 4,
        AttemptOutcome::Lost => 5,
    }
}

pub(super) fn read_index(outcome: ResultReadOutcome) -> usize {
    match outcome {
        ResultReadOutcome::Ok => 0,
        ResultReadOutcome::Expired => 1,
        ResultReadOutcome::Mismatch => 2,
        ResultReadOutcome::NotFound => 3,
    }
}

pub(super) fn remote_execute_index(outcome: RemoteExecuteOutcome) -> usize {
    match outcome {
        RemoteExecuteOutcome::Executed => 0,
        RemoteExecuteOutcome::Fallback => 1,
        RemoteExecuteOutcome::Indeterminate => 2,
        RemoteExecuteOutcome::Panic => 3,
        RemoteExecuteOutcome::NoExecutor => 4,
        RemoteExecuteOutcome::AffinityUnavailable => 5,
    }
}

pub(super) fn seen_transfer_index(outcome: SeenTransferOutcome) -> usize {
    match outcome {
        SeenTransferOutcome::Applied => 0,
        SeenTransferOutcome::Stale => 1,
        SeenTransferOutcome::Unknown => 2,
        SeenTransferOutcome::Failed => 3,
    }
}

fn mode_index(mode: TaskMode) -> usize {
    match mode {
        TaskMode::Normal => 0,
        TaskMode::Map => 1,
        TaskMode::MapReduce => 2,
    }
}

fn origin_index(origin: &TaskOrigin) -> usize {
    match origin {
        TaskOrigin::Instance(crate::InstanceTrigger::Now) => 0,
        TaskOrigin::Instance(crate::InstanceTrigger::At(_)) => 1,
        TaskOrigin::Instance(crate::InstanceTrigger::After(_)) => 2,
        TaskOrigin::Cron(_) => 3,
    }
}

fn write_gauge(output: &mut String, name: &str, value: usize) {
    let _ = writeln!(output, "# TYPE {name} gauge");
    let _ = writeln!(output, "{name} {value}");
}

fn write_labeled(
    output: &mut String,
    name: &str,
    first: &str,
    first_values: &[&str],
    second: &str,
    second_values: &[&str],
    slots: &[AtomicU64],
) {
    let _ = writeln!(output, "# TYPE {name} counter");
    for (mode, mode_name) in first_values.iter().enumerate() {
        for (trigger, trigger_name) in second_values.iter().enumerate() {
            let value = slots[mode * second_values.len() + trigger].load(Ordering::Relaxed);
            let _ = writeln!(
                output,
                "{name}{{{first}=\"{mode_name}\",{second}=\"{trigger_name}\"}} {value}"
            );
        }
    }
}

pub(super) fn write_single_labeled(
    output: &mut String,
    name: &str,
    label: &str,
    values: &[&str],
    slots: &[AtomicU64],
) {
    let _ = writeln!(output, "# TYPE {name} counter");
    for (index, value_name) in values.iter().enumerate() {
        let value = slots[index].load(Ordering::Relaxed);
        let _ = writeln!(output, "{name}{{{label}=\"{value_name}\"}} {value}");
    }
}
