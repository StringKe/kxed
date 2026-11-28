use super::labels::{
    ATTEMPTS, CANCELS, HANDOFFS, MODES, OCCURRENCES, READS, REJECT_REASONS, REMOTE_OUTCOMES,
    ROUTES, SEEN_TRANSFERS, SETTLEMENT_IGNORES, TERMINALS, TRIGGERS,
};
use super::{TaskGaugeSnapshot, TaskMetrics};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

type SingleLabeled<'a> = (&'a str, &'a str, &'a str, &'a [&'a str], &'a [AtomicU64]);

const GAUGES: [(&str, &str); 12] = [
    ("kxed_task_ready_items", "Tasks waiting in the ready queue."),
    (
        "kxed_task_ready_bytes",
        "Encoded bytes held by the ready queue.",
    ),
    (
        "kxed_task_scheduled_items",
        "Tasks waiting for their trigger time.",
    ),
    (
        "kxed_task_scheduled_bytes",
        "Encoded bytes held by scheduled Tasks.",
    ),
    (
        "kxed_task_running_items",
        "Task attempts currently executing in this process.",
    ),
    ("kxed_task_roots", "Map and MapReduce roots currently open."),
    ("kxed_task_children", "Map children currently open."),
    (
        "kxed_task_results_items",
        "Terminal results kept until their retention expires.",
    ),
    (
        "kxed_task_results_bytes",
        "Encoded bytes of retained terminal results.",
    ),
    (
        "kxed_task_result_reserved_bytes",
        "Result bytes reserved by admitted Tasks.",
    ),
    (
        "kxed_task_cron_schedules",
        "Cron schedules known to this process.",
    ),
    (
        "kxed_task_cron_occurrences",
        "Cron occurrences tracked by this process.",
    ),
];

/// Prometheus 文本渲染：只读取原子计数，不参与写路径的并发同步。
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
        let values = [
            gauges.ready_items,
            gauges.ready_bytes,
            gauges.scheduled_items,
            gauges.scheduled_bytes,
            gauges.running,
            gauges.roots,
            gauges.children,
            gauges.results_items,
            gauges.results_bytes,
            gauges.result_reserved_bytes,
            gauges.cron_schedules,
            gauges.cron_occurrences,
        ];
        for ((name, help), value) in GAUGES.iter().zip(values) {
            write_header(&mut output, name, "gauge", help);
            let _ = writeln!(output, "{name} {value}");
        }
        self.render_counters(&mut output);
        self.duration.render(&mut output);
        self.queue_wait.render(&mut output);
        output
    }

    fn render_counters(&self, output: &mut String) {
        write_labeled(
            output,
            (
                "kxed_task_start_total",
                "Tasks admitted, by mode and trigger.",
            ),
            ("mode", &MODES),
            ("trigger", &TRIGGERS),
            &self.start,
        );
        write_labeled(
            output,
            (
                "kxed_task_terminal_total",
                "Tasks settled, by mode and terminal state.",
            ),
            ("mode", &MODES),
            ("state", &TERMINALS),
            &self.terminal,
        );
        let single: [SingleLabeled<'_>; 11] = [
            (
                "kxed_task_reject_total",
                "Task submissions rejected at admission, by reason.",
                "scope=\"admission\",reason",
                &REJECT_REASONS,
                &self.reject,
            ),
            (
                "kxed_task_attempt_total",
                "Task attempts finished, by outcome; timeout is only the local attempt deadline.",
                "outcome",
                &ATTEMPTS,
                &self.attempt,
            ),
            (
                "kxed_task_settlement_ignore_total",
                "Late or fenced settlements ignored, by reason.",
                "reason",
                &SETTLEMENT_IGNORES,
                &self.settlement_ignore,
            ),
            (
                "kxed_task_route_total",
                "Task attempts routed locally or to another process.",
                "scope",
                &ROUTES,
                &self.route,
            ),
            (
                "kxed_task_cancel_total",
                "Task cancellation requests, by outcome.",
                "outcome",
                &CANCELS,
                &self.cancel,
            ),
            (
                "kxed_task_result_read_total",
                "Task result reads, by outcome.",
                "outcome",
                &READS,
                &self.read,
            ),
            (
                "kxed_task_lookup_total",
                "Task lookups by id, by outcome; ok means a record was found.",
                "outcome",
                &READS,
                &self.lookup,
            ),
            (
                "kxed_task_cron_occurrence_total",
                "Cron occurrences handled, by outcome.",
                "outcome",
                &OCCURRENCES,
                &self.occurrence,
            ),
            (
                "kxed_task_remote_execute_total",
                "Remote execution attempts seen by the coordinator, by outcome.",
                "outcome",
                &REMOTE_OUTCOMES,
                &self.remote,
            ),
            (
                "kxed_task_handoff_total",
                "Stored Task attempts handed back to storage, by outcome.",
                "outcome",
                &HANDOFFS,
                &self.handoff,
            ),
            (
                "kxed_task_cron_seen_transfer_total",
                "Cron seen-window handoffs, by outcome.",
                "outcome",
                &SEEN_TRANSFERS,
                &self.seen_transfer,
            ),
        ];
        for (name, help, label, values, slots) in single {
            write_single_labeled(output, name, help, label, values, slots);
        }
        self.cron_control.render(output);
        if let Some(group) = self.group.get() {
            group.render(output);
        }
        write_counter(
            output,
            "kxed_task_cron_migration_total",
            "Cron ownership flips between owned and foreign.",
            self.migration.load(Ordering::Relaxed),
        );
        write_counter(
            output,
            "kxed_task_cron_placement_unavailable_total",
            "Cron placement lookups that returned unavailable.",
            self.placement_unavailable.load(Ordering::Relaxed),
        );
    }
}

pub(super) fn write_header(output: &mut String, name: &str, kind: &str, help: &str) {
    let _ = writeln!(output, "# HELP {name} {help}");
    let _ = writeln!(output, "# TYPE {name} {kind}");
}

pub(super) fn write_counter(output: &mut String, name: &str, help: &str, value: u64) {
    write_header(output, name, "counter", help);
    let _ = writeln!(output, "{name} {value}");
}

fn write_labeled(
    output: &mut String,
    (name, help): (&str, &str),
    (first, first_values): (&str, &[&str]),
    (second, second_values): (&str, &[&str]),
    slots: &[AtomicU64],
) {
    write_header(output, name, "counter", help);
    for (row, first_value) in first_values.iter().enumerate() {
        for (column, second_value) in second_values.iter().enumerate() {
            let value = slots[row * second_values.len() + column].load(Ordering::Relaxed);
            let _ = writeln!(
                output,
                "{name}{{{first}=\"{first_value}\",{second}=\"{second_value}\"}} {value}"
            );
        }
    }
}

pub(super) fn write_single_labeled(
    output: &mut String,
    name: &str,
    help: &str,
    label: &str,
    values: &[&str],
    slots: &[AtomicU64],
) {
    write_header(output, name, "counter", help);
    for (index, value_name) in values.iter().enumerate() {
        let value = slots[index].load(Ordering::Relaxed);
        let _ = writeln!(output, "{name}{{{label}=\"{value_name}\"}} {value}");
    }
}
