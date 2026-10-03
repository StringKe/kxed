use super::labels::{MODES, TERMINALS};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const NAME: &str = "kxed_task_duration_seconds";
const BOUNDS: [f64; 16] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0, 300.0, 900.0, 3600.0,
];
const SERIES: usize = MODES.len() * TERMINALS.len();

/// 每个 (mode, status) 一组非累计桶，渲染时累加成 Prometheus 的 `le` 语义；最后一格是 `+Inf`。
#[derive(Default)]
pub(super) struct DurationHistogram {
    buckets: [[AtomicU64; BOUNDS.len() + 1]; SERIES],
    sum_nanos: [AtomicU64; SERIES],
    count: [AtomicU64; SERIES],
}

impl DurationHistogram {
    pub fn record(&self, series: usize, elapsed: Duration) {
        let seconds = elapsed.as_secs_f64();
        let bucket = BOUNDS
            .iter()
            .position(|bound| seconds <= *bound)
            .unwrap_or(BOUNDS.len());
        self.buckets[series][bucket].fetch_add(1, Ordering::Relaxed);
        self.sum_nanos[series].fetch_add(
            u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX),
            Ordering::Relaxed,
        );
        self.count[series].fetch_add(1, Ordering::Relaxed);
    }

    pub fn render(&self, output: &mut String) {
        super::render::write_header(
            output,
            NAME,
            "histogram",
            "Task time from admission to its terminal state, by mode and terminal status.",
        );
        for (mode_index, mode) in MODES.iter().enumerate() {
            for (status_index, status) in TERMINALS.iter().enumerate() {
                let series = mode_index * TERMINALS.len() + status_index;
                let count = self.count[series].load(Ordering::Relaxed);
                if count == 0 {
                    continue;
                }
                let labels = format!("mode=\"{mode}\",status=\"{status}\"");
                let mut cumulative = 0;
                for (bucket, slot) in self.buckets[series].iter().enumerate() {
                    cumulative += slot.load(Ordering::Relaxed);
                    let le = BOUNDS
                        .get(bucket)
                        .map_or_else(|| "+Inf".to_owned(), ToString::to_string);
                    let _ = writeln!(output, "{NAME}_bucket{{{labels},le=\"{le}\"}} {cumulative}");
                }
                let sum = self.sum_nanos[series].load(Ordering::Relaxed) as f64 / 1e9;
                let _ = writeln!(output, "{NAME}_sum{{{labels}}} {sum}");
                let _ = writeln!(output, "{NAME}_count{{{labels}}} {count}");
            }
        }
    }
}
