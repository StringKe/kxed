use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub(super) const QUANTILES: [f64; 7] = [0.0, 0.5, 0.9, 0.95, 0.99, 0.999, 1.0];
const BUCKET_COUNT: usize = 3;
const BUCKET_DURATION: Duration = Duration::from_secs(20);
const GAMMA: f64 = 1.01;
const MIN_POSITIVE_LOG_VALUE: f64 = 1e-12;

#[derive(Clone, Debug)]
struct WindowBucket {
    active: bool,
    count: u64,
    min: f64,
    max: f64,
    zeros: u64,
    positive: BTreeMap<i32, u64>,
    negative: BTreeMap<i32, u64>,
}

impl Default for WindowBucket {
    fn default() -> Self {
        Self {
            active: false,
            count: 0,
            min: f64::INFINITY,
            max: f64::NEG_INFINITY,
            zeros: 0,
            positive: BTreeMap::new(),
            negative: BTreeMap::new(),
        }
    }
}

impl WindowBucket {
    fn reset(&mut self, active: bool) {
        self.active = active;
        self.count = 0;
        self.min = f64::INFINITY;
        self.max = f64::NEG_INFINITY;
        self.zeros = 0;
        self.positive.clear();
        self.negative.clear();
    }

    fn add_many(&mut self, value: f64, count: u64) {
        if count == 0 {
            return;
        }
        self.active = true;
        self.count = self.count.saturating_add(count);
        if value < self.min {
            self.min = value;
        }
        if value > self.max {
            self.max = value;
        }
        if value.abs() < MIN_POSITIVE_LOG_VALUE {
            self.zeros = self.zeros.saturating_add(count);
        } else if value > 0.0 {
            let index = log_index(value);
            let entry = self.positive.entry(index).or_insert(0);
            *entry = entry.saturating_add(count);
        } else {
            let index = log_index(-value);
            let entry = self.negative.entry(index).or_insert(0);
            *entry = entry.saturating_add(count);
        }
    }
}

fn log_index(positive: f64) -> i32 {
    (positive.ln() / GAMMA.ln()).floor() as i32
}

fn bucket_midpoint(index: i32) -> f64 {
    let lower = GAMMA.powi(index);
    lower * (1.0 + GAMMA) * 0.5
}

pub(super) struct SummarySnapshot {
    pub(super) quantiles: [(f64, f64); QUANTILES.len()],
    pub(super) sum: f64,
    pub(super) count: u64,
}

#[derive(Default)]
pub(super) struct RollingSummary {
    total_count: u64,
    total_sum: f64,
    current_start: Option<Instant>,
    current_index: usize,
    buckets: [WindowBucket; BUCKET_COUNT],
}

impl RollingSummary {
    pub(super) fn record(&mut self, value: f64, ts: Instant) {
        self.record_many(value, 1, ts);
    }

    pub(super) fn record_many(&mut self, value: f64, count: usize, ts: Instant) {
        if count == 0 || !value.is_finite() {
            return;
        }
        let count_u64 = count as u64;
        self.total_count = self.total_count.saturating_add(count_u64);
        self.total_sum += value * (count as f64);
        let bucket_index = self.bucket_at(ts);
        if let Some(index) = bucket_index {
            self.buckets[index].add_many(value, count_u64);
        }
    }

    pub(super) fn snapshot(&mut self, now: Instant) -> SummarySnapshot {
        self.advance_to(now);
        let mut active_count = 0u64;
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        let mut zeros = 0u64;
        let mut positive: BTreeMap<i32, u64> = BTreeMap::new();
        let mut negative: BTreeMap<i32, u64> = BTreeMap::new();

        for bucket in &self.buckets {
            if !bucket.active || bucket.count == 0 {
                continue;
            }
            active_count += bucket.count;
            min = min.min(bucket.min);
            max = max.max(bucket.max);
            zeros += bucket.zeros;
            for (&idx, &cnt) in &bucket.positive {
                *positive.entry(idx).or_insert(0) += cnt;
            }
            for (&idx, &cnt) in &bucket.negative {
                *negative.entry(idx).or_insert(0) += cnt;
            }
        }

        let quantiles = QUANTILES.map(|q| {
            let value = if active_count == 0 {
                0.0
            } else if q <= 0.0 {
                min
            } else if q >= 1.0 {
                max
            } else {
                let target = ((q * active_count as f64).ceil() as u64).clamp(1, active_count);
                resolve_rank(target, min, max, zeros, &negative, &positive)
            };
            (q, value)
        });

        SummarySnapshot {
            quantiles,
            sum: self.total_sum,
            count: self.total_count,
        }
    }

    fn advance_to(&mut self, ts: Instant) {
        let Some(start) = self.current_start else {
            return;
        };
        if ts < start + BUCKET_DURATION {
            return;
        }
        let steps = ((ts - start).as_nanos() / BUCKET_DURATION.as_nanos()) as usize;
        if steps >= BUCKET_COUNT {
            for bucket in &mut self.buckets {
                bucket.reset(false);
            }
            self.current_index = 0;
            self.current_start = Some(ts);
            self.buckets[0].reset(true);
            return;
        }
        for _ in 0..steps {
            self.current_index = (self.current_index + 1) % BUCKET_COUNT;
            self.buckets[self.current_index].reset(true);
        }
        self.current_start = Some(start + BUCKET_DURATION * steps as u32);
    }

    fn bucket_at(&mut self, ts: Instant) -> Option<usize> {
        let Some(start) = self.current_start else {
            self.current_start = Some(ts);
            self.current_index = 0;
            self.buckets[0].reset(true);
            return Some(0);
        };
        if ts >= start + BUCKET_DURATION {
            self.advance_to(ts);
            return Some(self.current_index);
        }
        if ts >= start {
            return Some(self.current_index);
        }
        let back = ((start - ts).as_nanos() / BUCKET_DURATION.as_nanos()) as usize + 1;
        if back >= BUCKET_COUNT {
            return None;
        }
        Some((self.current_index + BUCKET_COUNT - back) % BUCKET_COUNT)
    }
}

fn resolve_rank(
    target: u64,
    min: f64,
    max: f64,
    zeros: u64,
    negative: &BTreeMap<i32, u64>,
    positive: &BTreeMap<i32, u64>,
) -> f64 {
    let mut seen = 0u64;
    for (&idx, &cnt) in negative.iter().rev() {
        seen += cnt;
        if seen >= target {
            return (-bucket_midpoint(idx)).clamp(min, max);
        }
    }
    seen += zeros;
    if seen >= target {
        return 0.0f64.clamp(min, max);
    }
    for (&idx, &cnt) in positive {
        seen += cnt;
        if seen >= target {
            return bucket_midpoint(idx).clamp(min, max);
        }
    }
    max
}
