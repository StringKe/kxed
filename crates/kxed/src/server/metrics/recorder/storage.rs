use super::render::sanitize_metric_name;
use super::summary::RollingSummary;
use metrics::{
    Counter, CounterFn, Gauge, GaugeFn, Histogram, HistogramFn, Key, KeyName, Metadata, Recorder,
    SharedString, Unit,
};
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

#[derive(Default)]
pub(super) struct CounterSlot(AtomicU64);

impl CounterSlot {
    pub(super) fn load(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }
}

impl CounterFn for CounterSlot {
    fn increment(&self, value: u64) {
        self.0.fetch_add(value, Ordering::Relaxed);
    }

    fn absolute(&self, value: u64) {
        self.0.fetch_max(value, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(super) struct GaugeSlot(AtomicU64);

impl GaugeSlot {
    pub(super) fn load(&self) -> f64 {
        f64::from_bits(self.0.load(Ordering::Acquire))
    }

    fn update(&self, op: impl Fn(f64) -> f64) {
        let mut current = self.0.load(Ordering::Relaxed);
        loop {
            let next = op(f64::from_bits(current)).to_bits();
            match self
                .0
                .compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => break,
                Err(actual) => current = actual,
            }
        }
    }
}

impl GaugeFn for GaugeSlot {
    fn increment(&self, value: f64) {
        self.update(|current| current + value);
    }

    fn decrement(&self, value: f64) {
        self.update(|current| current - value);
    }

    fn set(&self, value: f64) {
        self.0.store(value.to_bits(), Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(super) struct HistogramSlot {
    buffer: Mutex<Vec<(f64, Instant)>>,
}

impl HistogramSlot {
    pub(super) fn drain(&self) -> Vec<(f64, Instant)> {
        std::mem::take(&mut *self.buffer.lock())
    }
}

impl HistogramFn for HistogramSlot {
    fn record(&self, value: f64) {
        self.buffer.lock().push((value, Instant::now()));
    }

    fn record_many(&self, value: f64, count: usize) {
        if count == 0 {
            return;
        }
        let now = Instant::now();
        let mut buffer = self.buffer.lock();
        buffer.reserve(count);
        buffer.extend(std::iter::repeat_n((value, now), count));
    }
}

#[derive(Default)]
pub(super) struct RecorderState {
    pub(super) descriptions: RwLock<HashMap<String, SharedString>>,
    pub(super) counters: RwLock<HashMap<Key, Arc<CounterSlot>>>,
    pub(super) gauges: RwLock<HashMap<Key, Arc<GaugeSlot>>>,
    pub(super) histograms: RwLock<HashMap<Key, Arc<HistogramSlot>>>,
    pub(super) summaries: Mutex<HashMap<Key, RollingSummary>>,
}

impl RecorderState {
    pub(super) fn record_description(&self, key: KeyName, description: SharedString) {
        let name = sanitize_metric_name(key.as_str());
        self.descriptions.write().insert(name, description);
    }

    pub(super) fn get_or_register_counter(&self, key: &Key) -> Arc<CounterSlot> {
        if let Some(slot) = self.counters.read().get(key) {
            return Arc::clone(slot);
        }
        let mut guard = self.counters.write();
        Arc::clone(guard.entry(key.clone()).or_default())
    }

    pub(super) fn get_or_register_gauge(&self, key: &Key) -> Arc<GaugeSlot> {
        if let Some(slot) = self.gauges.read().get(key) {
            return Arc::clone(slot);
        }
        let mut guard = self.gauges.write();
        Arc::clone(guard.entry(key.clone()).or_default())
    }

    pub(super) fn get_or_register_histogram(&self, key: &Key) -> Arc<HistogramSlot> {
        if let Some(slot) = self.histograms.read().get(key) {
            return Arc::clone(slot);
        }
        let mut guard = self.histograms.write();
        Arc::clone(guard.entry(key.clone()).or_default())
    }

    pub(super) fn drain_histograms(&self) {
        let entries: Vec<(Key, Arc<HistogramSlot>)> = self
            .histograms
            .read()
            .iter()
            .map(|(key, slot)| (key.clone(), Arc::clone(slot)))
            .collect();
        if entries.is_empty() {
            return;
        }
        let mut summaries = self.summaries.lock();
        for (key, slot) in entries {
            let samples = slot.drain();
            let summary = summaries.entry(key).or_default();
            for (value, ts) in samples {
                summary.record(value, ts);
            }
        }
    }
}

pub(super) struct LocalPrometheusRecorder {
    state: Arc<RecorderState>,
}

impl LocalPrometheusRecorder {
    pub(super) fn new(state: Arc<RecorderState>) -> Self {
        Self { state }
    }
}

impl Recorder for LocalPrometheusRecorder {
    fn describe_counter(&self, key: KeyName, _unit: Option<Unit>, description: SharedString) {
        self.state.record_description(key, description);
    }

    fn describe_gauge(&self, key: KeyName, _unit: Option<Unit>, description: SharedString) {
        self.state.record_description(key, description);
    }

    fn describe_histogram(&self, key: KeyName, _unit: Option<Unit>, description: SharedString) {
        self.state.record_description(key, description);
    }

    fn register_counter(&self, key: &Key, _metadata: &Metadata<'_>) -> Counter {
        Counter::from_arc(self.state.get_or_register_counter(key))
    }

    fn register_gauge(&self, key: &Key, _metadata: &Metadata<'_>) -> Gauge {
        Gauge::from_arc(self.state.get_or_register_gauge(key))
    }

    fn register_histogram(&self, key: &Key, _metadata: &Metadata<'_>) -> Histogram {
        Histogram::from_arc(self.state.get_or_register_histogram(key))
    }
}
