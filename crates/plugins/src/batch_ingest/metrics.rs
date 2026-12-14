//! 攒批管道 Prometheus 指标与内存实时快照，指标名与标签严格遵守 `docs/maintainers/NAMING.md` 第 7 节。

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

/// 入队计数（Counter，标签 `name`、`outcome`）。
pub const METRIC_ENQUEUE_TOTAL: &str = "kxed_batch_ingest_enqueue_total";
/// 刷批结局计数（Counter，标签 `name`、`outcome`）。
pub const METRIC_FLUSH_TOTAL: &str = "kxed_batch_ingest_flush_total";
/// 单次刷批耗时（Histogram，单位秒，标签 `name`）。
pub const METRIC_FLUSH_DURATION_SECONDS: &str = "kxed_batch_ingest_flush_duration_seconds";
/// 落入死信的记录总数（Counter，标签 `name`）。
pub const METRIC_DEAD_LETTER_TOTAL: &str = "kxed_batch_ingest_dead_letter_total";
/// 当前缓冲待落盘的记录条数（Gauge，标签 `name`）。
pub const METRIC_BUFFERED_ITEMS: &str = "kxed_batch_ingest_buffered_items";
/// 当前缓冲待落盘的估算字节数（Gauge，标签 `name`）。
pub const METRIC_BUFFERED_BYTES: &str = "kxed_batch_ingest_buffered_bytes";

/// 单个攒批管道的运行期指标快照。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct BatchIngestMetricsSnapshot {
    pub buffered_items: usize,
    pub buffered_bytes: usize,
    pub enqueue_accept_total: u64,
    pub enqueue_reject_total: u64,
    pub flush_batch_total: u64,
    pub flush_item_total: u64,
    pub dead_letter_total: u64,
    pub is_draining: bool,
}

/// 管道内部的原子计数与水位存储，同步向 `metrics` 上报 Prometheus 系列。
pub(crate) struct PipelineCounters {
    pipeline: String,
    buffered_items: AtomicUsize,
    buffered_bytes: AtomicUsize,
    enqueue_accept_total: AtomicU64,
    enqueue_reject_total: AtomicU64,
    flush_batch_total: AtomicU64,
    flush_item_total: AtomicU64,
    dead_letter_total: AtomicU64,
    draining: AtomicBool,
}

impl PipelineCounters {
    pub(crate) fn new(pipeline: impl Into<String>) -> Self {
        let pipeline = pipeline.into();
        let counters = Self {
            pipeline,
            buffered_items: AtomicUsize::new(0),
            buffered_bytes: AtomicUsize::new(0),
            enqueue_accept_total: AtomicU64::new(0),
            enqueue_reject_total: AtomicU64::new(0),
            flush_batch_total: AtomicU64::new(0),
            flush_item_total: AtomicU64::new(0),
            dead_letter_total: AtomicU64::new(0),
            draining: AtomicBool::new(false),
        };
        counters.set_buffered(0, 0);
        counters
    }

    pub(crate) fn record_enqueue(&self, outcome: &'static str, count: u64) {
        if count == 0 {
            return;
        }
        if outcome == "accepted" {
            self.enqueue_accept_total
                .fetch_add(count, Ordering::Relaxed);
        } else {
            self.enqueue_reject_total
                .fetch_add(count, Ordering::Relaxed);
        }
        metrics::counter!(
            METRIC_ENQUEUE_TOTAL,
            "name" => self.pipeline.clone(),
            "outcome" => outcome,
        )
        .increment(count);
    }

    pub(crate) fn record_flush_outcome(
        &self,
        outcome: &'static str,
        elapsed: Duration,
        flushed_items: u64,
    ) {
        if outcome == "ok" {
            self.flush_batch_total.fetch_add(1, Ordering::Relaxed);
            self.flush_item_total
                .fetch_add(flushed_items, Ordering::Relaxed);
        }
        metrics::counter!(
            METRIC_FLUSH_TOTAL,
            "name" => self.pipeline.clone(),
            "outcome" => outcome,
        )
        .increment(1);
        metrics::histogram!(
            METRIC_FLUSH_DURATION_SECONDS,
            "name" => self.pipeline.clone(),
        )
        .record(elapsed.as_secs_f64());
    }

    pub(crate) fn record_dead_letter(&self, count: u64) {
        if count == 0 {
            return;
        }
        self.dead_letter_total.fetch_add(count, Ordering::Relaxed);
        metrics::counter!(
            METRIC_DEAD_LETTER_TOTAL,
            "name" => self.pipeline.clone(),
        )
        .increment(count);
    }

    pub(crate) fn set_buffered(&self, items: usize, bytes: usize) {
        self.buffered_items.store(items, Ordering::Release);
        self.buffered_bytes.store(bytes, Ordering::Release);
        metrics::gauge!(METRIC_BUFFERED_ITEMS, "name" => self.pipeline.clone()).set(items as f64);
        metrics::gauge!(METRIC_BUFFERED_BYTES, "name" => self.pipeline.clone()).set(bytes as f64);
    }

    pub(crate) fn set_draining(&self, draining: bool) {
        self.draining.store(draining, Ordering::Release);
    }

    pub(crate) fn snapshot(&self) -> BatchIngestMetricsSnapshot {
        BatchIngestMetricsSnapshot {
            buffered_items: self.buffered_items.load(Ordering::Acquire),
            buffered_bytes: self.buffered_bytes.load(Ordering::Acquire),
            enqueue_accept_total: self.enqueue_accept_total.load(Ordering::Relaxed),
            enqueue_reject_total: self.enqueue_reject_total.load(Ordering::Relaxed),
            flush_batch_total: self.flush_batch_total.load(Ordering::Relaxed),
            flush_item_total: self.flush_item_total.load(Ordering::Relaxed),
            dead_letter_total: self.dead_letter_total.load(Ordering::Relaxed),
            is_draining: self.draining.load(Ordering::Acquire),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use metrics::{
        Counter, Gauge, Histogram, Key, KeyName, Metadata, Recorder, SharedString, Unit,
    };
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    #[derive(Default)]
    struct SeenMetrics(Mutex<BTreeSet<String>>);

    impl SeenMetrics {
        fn record_key(&self, key: &Key) {
            let labels: Vec<String> = key
                .labels()
                .map(|label| format!("{}={}", label.key(), label.value()))
                .collect();
            self.0
                .lock()
                .unwrap()
                .insert(format!("{}{{{}}}", key.name(), labels.join(",")));
        }
    }

    impl Recorder for SeenMetrics {
        fn describe_counter(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
        fn describe_gauge(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
        fn describe_histogram(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}

        fn register_counter(&self, key: &Key, _: &Metadata<'_>) -> Counter {
            self.record_key(key);
            Counter::noop()
        }

        fn register_gauge(&self, key: &Key, _: &Metadata<'_>) -> Gauge {
            self.record_key(key);
            Gauge::noop()
        }

        fn register_histogram(&self, key: &Key, _: &Metadata<'_>) -> Histogram {
            self.record_key(key);
            Histogram::noop()
        }
    }

    #[test]
    fn all_six_prometheus_metrics_emit_expected_names_and_labels() {
        let recorder = SeenMetrics::default();
        metrics::with_local_recorder(&recorder, || {
            let counters = PipelineCounters::new("events");
            counters.record_enqueue("accepted", 5);
            counters.record_enqueue("overloaded", 1);
            counters.record_flush_outcome("ok", Duration::from_millis(12), 5);
            counters.record_dead_letter(1);
            counters.set_buffered(4, 256);
        });
        let seen = recorder.0.lock().unwrap();
        assert!(
            seen.contains("kxed_batch_ingest_enqueue_total{name=events,outcome=accepted}"),
            "{seen:?}"
        );
        assert!(
            seen.contains("kxed_batch_ingest_enqueue_total{name=events,outcome=overloaded}"),
            "{seen:?}"
        );
        assert!(
            seen.contains("kxed_batch_ingest_flush_total{name=events,outcome=ok}"),
            "{seen:?}"
        );
        assert!(
            seen.contains("kxed_batch_ingest_flush_duration_seconds{name=events}"),
            "{seen:?}"
        );
        assert!(
            seen.contains("kxed_batch_ingest_dead_letter_total{name=events}"),
            "{seen:?}"
        );
        assert!(
            seen.contains("kxed_batch_ingest_buffered_items{name=events}"),
            "{seen:?}"
        );
        assert!(
            seen.contains("kxed_batch_ingest_buffered_bytes{name=events}"),
            "{seen:?}"
        );
    }
}
