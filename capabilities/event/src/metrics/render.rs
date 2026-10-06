use super::{EventMetrics, HandlerCounters};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

impl EventMetrics {
    pub(crate) fn render(&self, inflight_bytes: usize) -> String {
        let snapshot = self.snapshot(inflight_bytes);
        let mut output = String::new();
        render_by_identity(
            &mut output,
            "kxed_event_drop_total",
            "Event deliveries dropped before a subscriber ran them, by identity.",
            &self.drop_by_identity,
        );
        header(
            &mut output,
            "kxed_event_inflight_bytes",
            "gauge",
            "Event payload bytes queued for local subscribers.",
        );
        let _ = writeln!(
            output,
            "kxed_event_inflight_bytes {}",
            snapshot.inflight_bytes
        );
        header(
            &mut output,
            "kxed_event_admission_reject_total",
            "counter",
            "Event deliveries refused because a byte or item budget was full, by scope.",
        );
        for (scope, value) in [
            ("process_bytes", snapshot.process_byte_reject_total),
            ("subscriber_bytes", snapshot.subscriber_byte_reject_total),
            ("subscriber_items", snapshot.subscriber_item_reject_total),
        ] {
            let _ = writeln!(
                output,
                "kxed_event_admission_reject_total{{scope=\"{scope}\"}} {value}"
            );
        }
        header(
            &mut output,
            "kxed_event_decode_reject_total",
            "counter",
            "Event payloads a subscriber could not decode, including trailing bytes.",
        );
        let _ = writeln!(
            output,
            "kxed_event_decode_reject_total {}",
            snapshot.decode_reject_total
        );
        header(
            &mut output,
            "kxed_event_panic_total",
            "counter",
            "Event handler invocations that panicked.",
        );
        let _ = writeln!(output, "kxed_event_panic_total {}", snapshot.panic_total);
        header(
            &mut output,
            "kxed_event_wire_reject_total",
            "counter",
            "Cross-process Event frames rejected before decoding the envelope.",
        );
        let _ = writeln!(
            output,
            "kxed_event_wire_reject_total {}",
            snapshot.wire_reject_total
        );
        render_by_identity(
            &mut output,
            "kxed_event_version_mismatch_total",
            "Cross-process Event frames dropped because the schema version differs, by identity.",
            &self.version_mismatch_by_identity,
        );
        render_by_identity(
            &mut output,
            "kxed_event_durable_skipped_total",
            "Plain emits of an Event whose only subscribers are durable; emit_durable is needed to run them, by identity.",
            &self.durable_skipped_by_identity,
        );
        render_handlers(&mut output, &self.handler_by_identity);
        output
    }
}

fn header(output: &mut String, name: &str, kind: &str, help: &str) {
    let _ = writeln!(output, "# HELP {name} {help}");
    let _ = writeln!(output, "# TYPE {name} {kind}");
}

fn render_handlers(output: &mut String, handlers: &HashMap<&'static str, HandlerCounters>) {
    header(
        output,
        "kxed_event_handler_total",
        "counter",
        "Event handler invocations completed, by identity.",
    );
    for (identity, counters) in handlers {
        let value = counters.completed.load(Ordering::Relaxed);
        let _ = writeln!(
            output,
            "kxed_event_handler_total{{identity=\"{identity}\"}} {value}"
        );
    }
    header(
        output,
        "kxed_event_handler_seconds_total",
        "counter",
        "Seconds spent in completed Event handler invocations, by identity.",
    );
    for (identity, counters) in handlers {
        let seconds = counters.nanos.load(Ordering::Relaxed) as f64 / 1e9;
        let _ = writeln!(
            output,
            "kxed_event_handler_seconds_total{{identity=\"{identity}\"}} {seconds}"
        );
    }
    header(
        output,
        "kxed_event_handler_inflight",
        "gauge",
        "Event handler invocations currently running, by identity.",
    );
    for (identity, counters) in handlers {
        let value = counters.inflight.load(Ordering::Relaxed);
        let _ = writeln!(
            output,
            "kxed_event_handler_inflight{{identity=\"{identity}\"}} {value}"
        );
    }
}

/// 只渲染本机注册过的 identity，且计数为 0 的行也保留：曲线从 0 抬起来
/// 才是可观测的信号，例如滚动升级期的 version mismatch 或某个慢 subscriber 开始丢弃。
fn render_by_identity(
    output: &mut String,
    name: &str,
    help: &str,
    counters: &HashMap<&'static str, AtomicU64>,
) {
    header(output, name, "counter", help);
    for (identity, counter) in counters {
        let _ = writeln!(
            output,
            "{name}{{identity=\"{identity}\"}} {}",
            counter.load(Ordering::Relaxed)
        );
    }
}
