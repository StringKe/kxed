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
const REJECT_REASONS: [&str; 10] = [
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
];
const ATTEMPTS: [&str; 6] = ["success", "business", "panic", "codec", "timeout", "lost"];
const IGNORED: [&str; 3] = ["stale", "duplicate", "generation"];
const ROUTES: [&str; 2] = ["local", "remote"];
const CANCELS: [&str; 2] = ["cancelled", "too_late"];
const READS: [&str; 4] = ["ok", "expired", "mismatch", "not_found"];
const OCCURRENCES: [&str; 3] = ["accepted", "skipped", "cancelled"];

#[derive(Default)]
pub(crate) struct TaskMetrics {
    started: [AtomicU64; 12],
    terminal: [AtomicU64; 15],
    reject: [AtomicU64; 10],
    attempt: [AtomicU64; 6],
    ignored: [AtomicU64; 3],
    route: [AtomicU64; 2],
    cancel: [AtomicU64; 2],
    read: [AtomicU64; 4],
    occurrence: [AtomicU64; 3],
    migration: AtomicU64,
    duration_nanos: AtomicU64,
}

#[derive(Default)]
pub(crate) struct TaskGaugeSnapshot {
    pub ready_items: usize,
    pub ready_bytes: usize,
    pub scheduled_items: usize,
    pub scheduled_bytes: usize,
    pub running: usize,
    pub roots: usize,
    pub children: usize,
    pub results_items: usize,
    pub results_bytes: usize,
    pub result_reserved_bytes: usize,
    pub cron_schedules: usize,
    pub cron_occurrences: usize,
}

impl TaskMetrics {
    pub fn record_started(&self, mode: TaskMode, origin: &TaskOrigin) {
        self.started[started_index(mode, origin)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_terminal(&self, mode: TaskMode, status: TaskStatus) {
        if let Some(index) = terminal_index(mode, status) {
            self.terminal[index].fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn record_reject(&self, error: &TaskSubmitError) {
        self.reject[reject_index(error)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_ignored(&self, reason: usize) {
        if let Some(slot) = self.ignored.get(reason) {
            slot.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn record_cancel(&self, too_late: bool) {
        self.cancel[usize::from(too_late)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn render_idle() -> String {
        Self::default().render(TaskGaugeSnapshot::default())
    }

    pub fn render(&self, gauges: TaskGaugeSnapshot) -> String {
        let mut output = String::new();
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
        let _ = writeln!(output, "# TYPE kxed_task_cron_migration_total counter");
        let _ = writeln!(
            output,
            "kxed_task_cron_migration_total {}",
            self.migration.load(Ordering::Relaxed)
        );
        let _ = writeln!(output, "# TYPE kxed_task_duration_seconds counter");
        let _ = writeln!(
            output,
            "kxed_task_duration_seconds {}",
            self.duration_nanos.load(Ordering::Relaxed) as f64 / 1e9
        );
        output
    }
}

fn started_index(mode: TaskMode, origin: &TaskOrigin) -> usize {
    mode_index(mode) * TRIGGERS.len() + origin_index(origin)
}

fn terminal_index(mode: TaskMode, status: TaskStatus) -> Option<usize> {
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

fn reject_index(error: &TaskSubmitError) -> usize {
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

fn write_single_labeled(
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
