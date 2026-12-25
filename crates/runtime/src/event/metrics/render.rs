use super::{EventMetrics, HandlerCounters};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

impl EventMetrics {
    pub(crate) fn render(&self, in_flight_bytes: usize) -> String {
        let snapshot = self.snapshot(in_flight_bytes);
        let mut output = String::new();
        render_by_name(
            &mut output,
            "kxed_event_drop_total",
            "Event deliveries dropped before a subscriber ran them, by Event name.",
            &self.drop_by_name,
            |output, name, value| {
                let _ = writeln!(output, "kxed_event_drop_total{{name=\"{name}\"}} {value}");
            },
        );
        header(
            &mut output,
            "kxed_event_in_flight_bytes",
            "gauge",
            "Event payload bytes queued for local subscribers.",
        );
        let _ = writeln!(
            output,
            "kxed_event_in_flight_bytes {}",
            snapshot.in_flight_bytes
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
        render_by_name(
            &mut output,
            "kxed_event_durable_skip_total",
            "EventService::emit calls on an Event that has durable subscribers, which it skips; kxed's ctx.emit runs every subscriber, by Event name.",
            &self.durable_skip_by_name,
            |output, name, value| {
                let _ = writeln!(
                    output,
                    "kxed_event_durable_skip_total{{name=\"{name}\"}} {value}"
                );
            },
        );
        render_by_name(
            &mut output,
            "kxed_event_handler_timeout_total",
            "Non-durable Event handler invocations cancelled after their runtime limit, by Event name.",
            &self.handler_timeout_by_name,
            |output, name, value| {
                let _ = writeln!(
                    output,
                    "kxed_event_handler_timeout_total{{name=\"{name}\"}} {value}"
                );
            },
        );
        render_handlers(&mut output, &self.handler_by_name);
        output
    }
}

fn header(output: &mut String, family: &str, kind: &str, help: &str) {
    let _ = writeln!(output, "# HELP {family} {help}");
    let _ = writeln!(output, "# TYPE {family} {kind}");
}

fn render_handlers(output: &mut String, handlers: &HashMap<&'static str, HandlerCounters>) {
    header(
        output,
        "kxed_event_handler_total",
        "counter",
        "Event handler invocations completed, by Event name.",
    );
    for (name, counters) in handlers {
        let value = counters.calls.load(Ordering::Relaxed);
        let _ = writeln!(
            output,
            "kxed_event_handler_total{{name=\"{name}\"}} {value}"
        );
    }
    header(
        output,
        "kxed_event_handler_seconds_total",
        "counter",
        "Seconds spent in completed Event handler invocations, by Event name.",
    );
    for (name, counters) in handlers {
        let seconds = counters.nanos.load(Ordering::Relaxed) as f64 / 1e9;
        let _ = writeln!(
            output,
            "kxed_event_handler_seconds_total{{name=\"{name}\"}} {seconds}"
        );
    }
    header(
        output,
        "kxed_event_handler_in_flight",
        "gauge",
        "Event handler invocations currently running, by Event name.",
    );
    for (name, counters) in handlers {
        let value = counters.in_flight.load(Ordering::Relaxed);
        let _ = writeln!(
            output,
            "kxed_event_handler_in_flight{{name=\"{name}\"}} {value}"
        );
    }
}

/// 只渲染本机注册过的 Event 名字，且计数为 0 的行也保留：曲线从 0 抬起来才是可观测的信号，例如某个慢 subscriber 开始丢弃。
fn render_by_name(
    output: &mut String,
    family: &str,
    help: &str,
    counters: &HashMap<&'static str, AtomicU64>,
    line: fn(&mut String, &str, u64),
) {
    header(output, family, "counter", help);
    for (name, counter) in counters {
        line(output, name, counter.load(Ordering::Relaxed));
    }
}
