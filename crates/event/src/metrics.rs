use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EventMetricsSnapshot {
    pub drop_total: u64,
    pub inflight_bytes: usize,
    pub process_byte_reject_total: u64,
    pub subscriber_byte_reject_total: u64,
    pub subscriber_item_reject_total: u64,
    pub decode_reject_total: u64,
    pub panic_total: u64,
}

#[derive(Default)]
pub(crate) struct EventMetrics {
    drop_total: AtomicU64,
    process_byte_reject_total: AtomicU64,
    subscriber_byte_reject_total: AtomicU64,
    subscriber_item_reject_total: AtomicU64,
    decode_reject_total: AtomicU64,
    panic_total: AtomicU64,
}

impl EventMetrics {
    pub(crate) fn record_process_reject(&self, subscribers: usize) {
        self.process_byte_reject_total
            .fetch_add(1, Ordering::Relaxed);
        self.drop_total
            .fetch_add(subscribers as u64, Ordering::Relaxed);
    }

    pub(crate) fn record_subscriber_bytes(&self) {
        self.subscriber_byte_reject_total
            .fetch_add(1, Ordering::Relaxed);
        self.record_drop();
    }

    pub(crate) fn record_subscriber_items(&self) {
        self.subscriber_item_reject_total
            .fetch_add(1, Ordering::Relaxed);
        self.record_drop();
    }

    pub(crate) fn record_closed(&self) {
        self.record_drop();
    }

    pub(crate) fn record_decode_reject(&self) {
        self.decode_reject_total.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_panic(&self) {
        self.panic_total.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn snapshot(&self, inflight_bytes: usize) -> EventMetricsSnapshot {
        EventMetricsSnapshot {
            drop_total: self.drop_total.load(Ordering::Relaxed),
            inflight_bytes,
            process_byte_reject_total: self.process_byte_reject_total.load(Ordering::Relaxed),
            subscriber_byte_reject_total: self.subscriber_byte_reject_total.load(Ordering::Relaxed),
            subscriber_item_reject_total: self.subscriber_item_reject_total.load(Ordering::Relaxed),
            decode_reject_total: self.decode_reject_total.load(Ordering::Relaxed),
            panic_total: self.panic_total.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn render(&self, inflight_bytes: usize) -> String {
        let snapshot = self.snapshot(inflight_bytes);
        let mut output = String::new();
        let _ = writeln!(output, "# TYPE kxed_event_drop_total counter");
        let _ = writeln!(output, "kxed_event_drop_total {}", snapshot.drop_total);
        let _ = writeln!(output, "# TYPE kxed_event_inflight_bytes gauge");
        let _ = writeln!(
            output,
            "kxed_event_inflight_bytes {}",
            snapshot.inflight_bytes
        );
        let _ = writeln!(output, "# TYPE kxed_event_admission_reject_total counter");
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
        let _ = writeln!(output, "# TYPE kxed_event_decode_reject_total counter");
        let _ = writeln!(
            output,
            "kxed_event_decode_reject_total {}",
            snapshot.decode_reject_total
        );
        let _ = writeln!(output, "# TYPE kxed_event_panic_total counter");
        let _ = writeln!(output, "kxed_event_panic_total {}", snapshot.panic_total);
        output
    }

    fn record_drop(&self) {
        self.drop_total.fetch_add(1, Ordering::Relaxed);
    }
}
