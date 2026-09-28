use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// 每档 5% 的对数分桶，覆盖 1us 到约 100s；桶数固定，饱和期间不随样本数分配内存。
const GROWTH: f64 = 1.05;
const BUCKETS: usize = 380;

pub struct Histogram {
    counts: Box<[AtomicU64]>,
}

impl Default for Histogram {
    fn default() -> Self {
        Self::new()
    }
}

impl Histogram {
    pub fn new() -> Self {
        Self {
            counts: (0..BUCKETS).map(|_| AtomicU64::new(0)).collect(),
        }
    }

    /// 分桶计数快照，供跨进程传回后用 `merge` 合并出总体分位。
    pub fn counts(&self) -> Vec<u64> {
        self.counts
            .iter()
            .map(|count| count.load(Ordering::Relaxed))
            .collect()
    }

    pub fn merge(&self, counts: &[u64]) {
        for (slot, count) in self.counts.iter().zip(counts) {
            slot.fetch_add(*count, Ordering::Relaxed);
        }
    }

    pub fn record(&self, elapsed: Duration) {
        let micros = elapsed.as_secs_f64() * 1e6;
        let index = if micros <= 1.0 {
            0
        } else {
            (micros.ln() / GROWTH.ln()).ceil() as usize
        };
        self.counts[index.min(BUCKETS - 1)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn total(&self) -> u64 {
        self.counts
            .iter()
            .map(|count| count.load(Ordering::Relaxed))
            .sum()
    }

    /// 返回分位所在桶的上沿，误差不超过一档。
    pub fn quantile(&self, quantile: f64) -> Duration {
        let total = self.total();
        if total == 0 {
            return Duration::ZERO;
        }
        let rank = ((total as f64) * quantile).ceil().max(1.0) as u64;
        let mut seen = 0;
        for (index, count) in self.counts.iter().enumerate() {
            seen += count.load(Ordering::Relaxed);
            if seen >= rank {
                return Duration::from_secs_f64(GROWTH.powi(index as i32) / 1e6);
            }
        }
        Duration::from_secs_f64(GROWTH.powi(BUCKETS as i32 - 1) / 1e6)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantiles_stay_within_one_bucket_of_the_recorded_values() {
        let histogram = Histogram::new();
        for micros in 1..=1_000 {
            histogram.record(Duration::from_micros(micros));
        }
        let p99 = histogram.quantile(0.99).as_secs_f64() * 1e6;
        assert!((990.0..=990.0 * GROWTH).contains(&p99), "{p99}");
        assert_eq!(histogram.total(), 1_000);
        histogram.record(Duration::from_secs(1_000));
        assert!(histogram.quantile(1.0) >= Duration::from_secs(90));
    }
}
