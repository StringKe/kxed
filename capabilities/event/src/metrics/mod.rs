use crate::log_gate::{RejectLog, RejectLogGate};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::time::Instant;

mod render;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EventMetricsSnapshot {
    pub drop_total: u64,
    pub inflight_bytes: usize,
    pub process_byte_reject_total: u64,
    pub subscriber_byte_reject_total: u64,
    pub subscriber_item_reject_total: u64,
    pub decode_reject_total: u64,
    pub panic_total: u64,
    pub version_mismatch_total: u64,
    pub wire_reject_total: u64,
    pub durable_skipped_total: u64,
    pub handler_total: u64,
    pub handler_nanos_total: u64,
    pub handler_inflight: u64,
}

/// handler 调用的完成数、累计耗时与在途数；handler 没有执行时限，卡住只能从这三项看出来。
#[derive(Default)]
struct HandlerCounters {
    completed: AtomicU64,
    nanos: AtomicU64,
    inflight: AtomicU64,
}

impl HandlerCounters {
    fn enter(&self) {
        self.inflight.fetch_add(1, Ordering::Relaxed);
    }

    fn leave(&self, nanos: u64) {
        self.completed.fetch_add(1, Ordering::Relaxed);
        self.nanos.fetch_add(nanos, Ordering::Relaxed);
        self.inflight.fetch_sub(1, Ordering::Relaxed);
    }
}

/// 一次 handler 调用的在途标记；Drop 时记完成与耗时，drain 放弃的在途调用同样计入。
pub(crate) struct HandlerTimer<'a> {
    metrics: &'a EventMetrics,
    identity: &'static str,
    started: Instant,
}

impl Drop for HandlerTimer<'_> {
    fn drop(&mut self) {
        let nanos = u64::try_from(self.started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.metrics.handlers.leave(nanos);
        if let Some(counters) = self.metrics.handler_by_identity.get(self.identity) {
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
    version_mismatch_total: AtomicU64,
    wire_reject_total: AtomicU64,
    durable_skipped_total: AtomicU64,
    // 按 identity 的计数表的标签基数在进程启动时就被本机注册的 identity 集合钉死，
    // 远端发来的任意 identity 不会新增 series。
    version_mismatch_by_identity: HashMap<&'static str, AtomicU64>,
    drop_by_identity: HashMap<&'static str, AtomicU64>,
    durable_skipped_by_identity: HashMap<&'static str, AtomicU64>,
    handlers: HandlerCounters,
    handler_by_identity: HashMap<&'static str, HandlerCounters>,
    reject_log: RejectLogGate,
}

fn counters(identities: &[&'static str]) -> HashMap<&'static str, AtomicU64> {
    identities
        .iter()
        .map(|identity| (*identity, AtomicU64::new(0)))
        .collect()
}

impl EventMetrics {
    pub(crate) fn with_identities(identities: impl Iterator<Item = &'static str>) -> Self {
        let identities = identities.collect::<Vec<_>>();
        Self {
            version_mismatch_by_identity: counters(&identities),
            drop_by_identity: counters(&identities),
            handler_by_identity: identities
                .iter()
                .map(|identity| (*identity, HandlerCounters::default()))
                .collect(),
            reject_log: RejectLogGate::with_identities(&identities),
            ..Self::default()
        }
    }

    /// 只有 durable 订阅者的 identity 才可能被普通 emit 跳过，series 只为它们预建。
    pub(crate) fn with_durable(mut self, identities: impl Iterator<Item = &'static str>) -> Self {
        self.durable_skipped_by_identity = counters(&identities.collect::<Vec<_>>());
        self
    }

    /// 放行时返回同一 identity、同一类拒绝在窗口内被压下的条数，`None` 表示这条 warn 不写。
    pub(crate) fn admit_reject_log(&self, identity: &str, kind: RejectLog) -> Option<u64> {
        self.reject_log.admit(identity, kind, Instant::now())
    }

    pub(crate) fn start_handler(&self, identity: &'static str) -> HandlerTimer<'_> {
        self.handlers.enter();
        if let Some(counters) = self.handler_by_identity.get(identity) {
            counters.enter();
        }
        HandlerTimer {
            metrics: self,
            identity,
            started: Instant::now(),
        }
    }

    pub(crate) fn record_version_mismatch(&self, identity: &str) {
        self.version_mismatch_total.fetch_add(1, Ordering::Relaxed);
        if let Some(counter) = self.version_mismatch_by_identity.get(identity) {
            counter.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn record_durable_skipped(&self, identity: &str) {
        self.durable_skipped_total.fetch_add(1, Ordering::Relaxed);
        if let Some(counter) = self.durable_skipped_by_identity.get(identity) {
            counter.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn record_wire_reject(&self) {
        self.wire_reject_total.fetch_add(1, Ordering::Relaxed);
    }

    /// 进程预算在 fan-out 之前整体拒绝，一次 emit 丢掉该 identity 的全部 subscriber delivery，
    /// 按 delivery 计才与其余 scope 和 `drop_total` 同单位。
    pub(crate) fn record_process_reject(&self, identity: &str, subscribers: usize) {
        let deliveries = subscribers as u64;
        self.process_byte_reject_total
            .fetch_add(deliveries, Ordering::Relaxed);
        self.record_drop(identity, deliveries);
    }

    pub(crate) fn record_subscriber_bytes(&self, identity: &str) {
        self.subscriber_byte_reject_total
            .fetch_add(1, Ordering::Relaxed);
        self.record_drop(identity, 1);
    }

    pub(crate) fn record_subscriber_items(&self, identity: &str) {
        self.subscriber_item_reject_total
            .fetch_add(1, Ordering::Relaxed);
        self.record_drop(identity, 1);
    }

    pub(crate) fn record_closed(&self, identity: &str) {
        self.record_drop(identity, 1);
    }

    pub(crate) fn record_abandoned(&self, identity: &str, deliveries: u64) {
        self.record_drop(identity, deliveries);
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
            version_mismatch_total: self.version_mismatch_total.load(Ordering::Relaxed),
            wire_reject_total: self.wire_reject_total.load(Ordering::Relaxed),
            durable_skipped_total: self.durable_skipped_total.load(Ordering::Relaxed),
            handler_total: self.handlers.completed.load(Ordering::Relaxed),
            handler_nanos_total: self.handlers.nanos.load(Ordering::Relaxed),
            handler_inflight: self.handlers.inflight.load(Ordering::Relaxed),
        }
    }

    fn record_drop(&self, identity: &str, deliveries: u64) {
        self.drop_total.fetch_add(deliveries, Ordering::Relaxed);
        if let Some(counter) = self.drop_by_identity.get(identity) {
            counter.fetch_add(deliveries, Ordering::Relaxed);
        }
    }
}
