use kxed_utils::log_gate::LogWindow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::time::Instant;

const REJECT_LOG_WINDOW: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RejectLog {
    Frame,
    Decode,
    Failed,
    DurableSkip,
    Timeout,
}

impl RejectLog {
    const fn index(self) -> usize {
        match self {
            Self::Frame => 0,
            Self::Decode => 1,
            Self::Failed => 2,
            Self::DurableSkip => 3,
            Self::Timeout => 4,
        }
    }
}

fn new_reject_windows() -> [LogWindow; 5] {
    std::array::from_fn(|_| LogWindow::new(REJECT_LOG_WINDOW))
}

struct RejectLogGate {
    registered: HashMap<&'static str, [LogWindow; 5]>,
    unregistered: [LogWindow; 5],
}

impl Default for RejectLogGate {
    fn default() -> Self {
        Self {
            registered: HashMap::new(),
            unregistered: new_reject_windows(),
        }
    }
}

impl RejectLogGate {
    fn with_names(names: &[&'static str]) -> Self {
        Self {
            registered: names
                .iter()
                .map(|name| (*name, new_reject_windows()))
                .collect(),
            unregistered: new_reject_windows(),
        }
    }

    fn admit(&self, name: &str, kind: RejectLog, now: Instant) -> Option<u64> {
        let windows = self.registered.get(name).unwrap_or(&self.unregistered);
        windows[kind.index()].admit(now.into_std())
    }
}

mod render;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EventMetricsSnapshot {
    pub drop_total: u64,
    pub in_flight_bytes: usize,
    pub process_byte_reject_total: u64,
    pub subscriber_byte_reject_total: u64,
    pub subscriber_item_reject_total: u64,
    pub decode_reject_total: u64,
    pub panic_total: u64,
    pub wire_reject_total: u64,
    pub durable_skip_total: u64,
    pub handler_timeout_total: u64,
    pub handler_total: u64,
    pub handler_nanos_total: u64,
    pub handler_in_flight: u64,
}

#[derive(Default)]
struct HandlerCounters {
    calls: AtomicU64,
    nanos: AtomicU64,
    in_flight: AtomicU64,
}

impl HandlerCounters {
    fn enter(&self) {
        self.in_flight.fetch_add(1, Ordering::Relaxed);
    }

    fn leave(&self, nanos: u64) {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.nanos.fetch_add(nanos, Ordering::Relaxed);
        self.in_flight.fetch_sub(1, Ordering::Relaxed);
    }
}

/// 一次 handler 调用的在途标记；Drop 时记完成与耗时，drain 放弃的在途调用同样计入。
pub(crate) struct HandlerTimer<'a> {
    metrics: &'a EventMetrics,
    name: &'static str,
    started: Instant,
}

impl Drop for HandlerTimer<'_> {
    fn drop(&mut self) {
        let nanos = u64::try_from(self.started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.metrics.handlers.leave(nanos);
        if let Some(counters) = self.metrics.handler_by_name.get(self.name) {
            counters.leave(nanos);
        }
    }
}

#[derive(Default)]
pub(crate) struct EventMetrics {
    drop_total: AtomicU64,
    process_byte_reject_total: AtomicU64,
    subscriber_byte_reject_total: AtomicU64,
    subscriber_item_reject_total: AtomicU64,
    decode_reject_total: AtomicU64,
    panic_total: AtomicU64,
    wire_reject_total: AtomicU64,
    durable_skip_total: AtomicU64,
    handler_timeout_total: AtomicU64,
    handler_timeout_by_name: HashMap<&'static str, AtomicU64>,
    // 按 name 标签的计数表的基数在进程启动时就被本机注册的 Event 名字集合钉死，远端发来的任意名字不会新增 series。
    drop_by_name: HashMap<&'static str, AtomicU64>,
    durable_skip_by_name: HashMap<&'static str, AtomicU64>,
    handlers: HandlerCounters,
    handler_by_name: HashMap<&'static str, HandlerCounters>,
    reject_log: RejectLogGate,
}

fn counters(names: &[&'static str]) -> HashMap<&'static str, AtomicU64> {
    names
        .iter()
        .map(|name| (*name, AtomicU64::new(0)))
        .collect()
}

impl EventMetrics {
    pub(crate) fn with_names(names: impl Iterator<Item = &'static str>) -> Self {
        let names = names.collect::<Vec<_>>();
        Self {
            drop_by_name: counters(&names),
            handler_timeout_by_name: counters(&names),
            handler_by_name: names
                .iter()
                .map(|name| (*name, HandlerCounters::default()))
                .collect(),
            reject_log: RejectLogGate::with_names(&names),
            ..Self::default()
        }
    }

    /// 有 durable 订阅者的 Event 才可能被普通 emit 跳过，series 只为它们预建。
    pub(crate) fn with_durable(mut self, names: impl Iterator<Item = &'static str>) -> Self {
        self.durable_skip_by_name = counters(&names.collect::<Vec<_>>());
        self
    }

    /// 放行时返回同一 Event、同一类拒绝在窗口内被压下的条数，`None` 表示这条 warn 不写。
    pub(crate) fn admit_reject_log(&self, name: &str, kind: RejectLog) -> Option<u64> {
        self.reject_log.admit(name, kind, Instant::now())
    }

    pub(crate) fn start_handler(&self, name: &'static str) -> HandlerTimer<'_> {
        self.handlers.enter();
        if let Some(counters) = self.handler_by_name.get(name) {
            counters.enter();
        }
        HandlerTimer {
            metrics: self,
            name,
            started: Instant::now(),
        }
    }

    pub(crate) fn record_durable_skip(&self, name: &str) {
        self.durable_skip_total.fetch_add(1, Ordering::Relaxed);
        if let Some(counter) = self.durable_skip_by_name.get(name) {
            counter.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn record_handler_timeout(&self, name: &str) {
        self.handler_timeout_total.fetch_add(1, Ordering::Relaxed);
        if let Some(counter) = self.handler_timeout_by_name.get(name) {
            counter.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn record_wire_reject(&self) {
        self.wire_reject_total.fetch_add(1, Ordering::Relaxed);
    }

    /// 进程预算在 fan-out 之前整体拒绝，一次 emit 丢掉该 Event 的全部 subscriber delivery，按 delivery 计才与其余 scope 和 `drop_total` 同单位。
    pub(crate) fn record_process_reject(&self, name: &str, subscribers: usize) {
        let deliveries = subscribers as u64;
        self.process_byte_reject_total
            .fetch_add(deliveries, Ordering::Relaxed);
        self.record_drop(name, deliveries);
    }

    pub(crate) fn record_subscriber_bytes(&self, name: &str) {
        self.subscriber_byte_reject_total
            .fetch_add(1, Ordering::Relaxed);
        self.record_drop(name, 1);
    }

    pub(crate) fn record_subscriber_items(&self, name: &str) {
        self.subscriber_item_reject_total
            .fetch_add(1, Ordering::Relaxed);
        self.record_drop(name, 1);
    }

    pub(crate) fn record_closed(&self, name: &str) {
        self.record_drop(name, 1);
    }

    pub(crate) fn record_abandoned(&self, name: &str, deliveries: u64) {
        self.record_drop(name, deliveries);
    }

    pub(crate) fn record_decode_reject(&self) {
        self.decode_reject_total.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_panic(&self) {
        self.panic_total.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn snapshot(&self, in_flight_bytes: usize) -> EventMetricsSnapshot {
        EventMetricsSnapshot {
            drop_total: self.drop_total.load(Ordering::Relaxed),
            in_flight_bytes,
            process_byte_reject_total: self.process_byte_reject_total.load(Ordering::Relaxed),
            subscriber_byte_reject_total: self.subscriber_byte_reject_total.load(Ordering::Relaxed),
            subscriber_item_reject_total: self.subscriber_item_reject_total.load(Ordering::Relaxed),
            decode_reject_total: self.decode_reject_total.load(Ordering::Relaxed),
            panic_total: self.panic_total.load(Ordering::Relaxed),
            wire_reject_total: self.wire_reject_total.load(Ordering::Relaxed),
            durable_skip_total: self.durable_skip_total.load(Ordering::Relaxed),
            handler_timeout_total: self.handler_timeout_total.load(Ordering::Relaxed),
            handler_total: self.handlers.calls.load(Ordering::Relaxed),
            handler_nanos_total: self.handlers.nanos.load(Ordering::Relaxed),
            handler_in_flight: self.handlers.in_flight.load(Ordering::Relaxed),
        }
    }

    fn record_drop(&self, name: &str, deliveries: u64) {
        self.drop_total.fetch_add(deliveries, Ordering::Relaxed);
        if let Some(counter) = self.drop_by_name.get(name) {
            counter.fetch_add(deliveries, Ordering::Relaxed);
        }
    }
}
