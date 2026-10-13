use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{PoisonError, RwLock};
use std::time::Duration;

const BOUNDS: [f64; 16] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0, 300.0, 900.0, 3600.0,
];

/// 一组标签的非累计桶，渲染时累加成 Prometheus 的 `le` 语义；最后一格是 `+Inf`。
#[derive(Default)]
struct Series {
    buckets: [AtomicU64; BOUNDS.len() + 1],
    sum_nanos: AtomicU64,
    count: AtomicU64,
}

impl Series {
    fn record(&self, elapsed: Duration) {
        let seconds = elapsed.as_secs_f64();
        let bucket = BOUNDS
            .iter()
            .position(|bound| seconds <= *bound)
            .unwrap_or(BOUNDS.len());
        self.buckets[bucket].fetch_add(1, Ordering::Relaxed);
        let nanos = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX);
        self.sum_nanos.fetch_add(nanos, Ordering::Relaxed);
        self.count.fetch_add(1, Ordering::Relaxed);
    }

    fn render(&self, output: &mut String, name: &str, labels: &str) {
        let mut cumulative = 0;
        for (bucket, slot) in self.buckets.iter().enumerate() {
            cumulative += slot.load(Ordering::Relaxed);
            let le = BOUNDS
                .get(bucket)
                .map_or_else(|| "+Inf".to_owned(), ToString::to_string);
            let _ = writeln!(output, "{name}_bucket{{{labels},le=\"{le}\"}} {cumulative}");
        }
        let sum = self.sum_nanos.load(Ordering::Relaxed) as f64 / 1e9;
        let _ = writeln!(output, "{name}_sum{{{labels}}} {sum}");
        let count = self.count.load(Ordering::Relaxed);
        let _ = writeln!(output, "{name}_count{{{labels}}} {count}");
    }
}

/// 标签含 Task 名与队列名，取值来自本进程注册的声明，集合有界；首次出现的组合才取写锁。
pub(super) struct LabeledHistogram<K> {
    series: RwLock<BTreeMap<K, Series>>,
}

impl<K: Ord> Default for LabeledHistogram<K> {
    fn default() -> Self {
        Self {
            series: RwLock::new(BTreeMap::new()),
        }
    }
}

impl<K: Ord + Copy> LabeledHistogram<K> {
    pub fn record(&self, key: K, elapsed: Duration) {
        let series = self.series.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(series) = series.get(&key) {
            series.record(elapsed);
            return;
        }
        drop(series);
        let mut series = self.series.write().unwrap_or_else(PoisonError::into_inner);
        series.entry(key).or_default().record(elapsed);
    }

    /// 只输出记录过的组合，`# HELP` 与 `# TYPE` 总是输出。
    pub fn render(
        &self,
        output: &mut String,
        (name, help): (&str, &str),
        labels: impl Fn(&K) -> String,
    ) {
        super::render::write_header(output, name, "histogram", help);
        let series = self.series.read().unwrap_or_else(PoisonError::into_inner);
        for (key, series) in series.iter() {
            series.render(output, name, &labels(key));
        }
    }
}

/// Prometheus 文本格式里标签值要转义反斜杠、双引号与换行。
pub(super) fn escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            other => escaped.push(other),
        }
    }
    escaped
}
