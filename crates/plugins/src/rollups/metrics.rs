//! 预聚合引擎 Prometheus 指标，指标名与标签严格对齐 `docs/maintainers/NAMING.md` 第 7 节。

use std::time::Duration;

/// 全局发布水位线落后当前物理时钟的秒数（Gauge）。
pub const METRIC_LAG_SECONDS: &str = "kxed_rollup_lag_seconds";
/// 每晚重扫纠偏发现并修正的漂移格数（Counter，标签 `name`）。
pub const METRIC_DRIFT_TOTAL: &str = "kxed_rollup_drift_total";
/// 单轮刻度重算与发布总耗时（Histogram，秒）。
pub const METRIC_ROUND_DURATION_SECONDS: &str = "kxed_rollup_round_duration_seconds";
/// 单轮写入汇总表的净变更行数（Counter，标签 `name`）。
pub const METRIC_WRITTEN_ROWS_TOTAL: &str = "kxed_rollup_written_rows_total";

pub(crate) fn record_lag(lag: Duration) {
    metrics::gauge!(METRIC_LAG_SECONDS).set(lag.as_secs_f64());
}

pub(crate) fn record_drift(rollup: &str, drifted_cells: u64) {
    if drifted_cells > 0 {
        metrics::counter!(METRIC_DRIFT_TOTAL, "name" => rollup.to_owned()).increment(drifted_cells);
    }
}

pub(crate) fn record_round_duration(elapsed: Duration) {
    metrics::histogram!(METRIC_ROUND_DURATION_SECONDS).record(elapsed.as_secs_f64());
}

pub(crate) fn record_written_rows(rollup: &str, rows: u64) {
    if rows > 0 {
        metrics::counter!(METRIC_WRITTEN_ROWS_TOTAL, "name" => rollup.to_owned()).increment(rows);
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

    impl Recorder for SeenMetrics {
        fn describe_counter(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
        fn describe_gauge(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
        fn describe_histogram(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}

        fn register_counter(&self, key: &Key, _: &Metadata<'_>) -> Counter {
            let labels: Vec<String> = key
                .labels()
                .map(|l| format!("{}={}", l.key(), l.value()))
                .collect();
            self.0
                .lock()
                .unwrap()
                .insert(format!("{}{{{}}}", key.name(), labels.join(",")));
            Counter::noop()
        }

        fn register_gauge(&self, key: &Key, _: &Metadata<'_>) -> Gauge {
            self.0.lock().unwrap().insert(key.name().to_owned());
            Gauge::noop()
        }

        fn register_histogram(&self, key: &Key, _: &Metadata<'_>) -> Histogram {
            self.0.lock().unwrap().insert(key.name().to_owned());
            Histogram::noop()
        }
    }

    #[test]
    fn all_four_prometheus_metrics_emit_expected_names_and_labels() {
        let recorder = SeenMetrics::default();
        metrics::with_local_recorder(&recorder, || {
            record_lag(Duration::from_secs(42));
            record_drift("event_rollups", 3);
            record_round_duration(Duration::from_millis(250));
            record_written_rows("event_rollups", 12);
        });
        let seen = recorder.0.lock().unwrap();
        assert!(seen.contains(METRIC_LAG_SECONDS), "{seen:?}");
        assert!(seen.contains(METRIC_ROUND_DURATION_SECONDS), "{seen:?}");
        assert!(
            seen.contains("kxed_rollup_drift_total{name=event_rollups}"),
            "{seen:?}"
        );
        assert!(
            seen.contains("kxed_rollup_written_rows_total{name=event_rollups}"),
            "{seen:?}"
        );
    }
}
