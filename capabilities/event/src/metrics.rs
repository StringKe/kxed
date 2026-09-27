use std::collections::HashMap;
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
    pub version_mismatch_total: u64,
    pub wire_reject_total: u64,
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
    // 两张按 identity 的计数表的标签基数在进程启动时就被本机注册的 identity 集合钉死，
    // 远端发来的任意 identity 不会新增 series。
    version_mismatch_by_identity: HashMap<&'static str, AtomicU64>,
    drop_by_identity: HashMap<&'static str, AtomicU64>,
}

impl EventMetrics {
    pub(crate) fn with_identities(identities: impl Iterator<Item = &'static str>) -> Self {
        let identities = identities.collect::<Vec<_>>();
        let counters = || {
            identities
                .iter()
                .map(|identity| (*identity, AtomicU64::new(0)))
                .collect()
        };
        Self {
            version_mismatch_by_identity: counters(),
            drop_by_identity: counters(),
            ..Self::default()
        }
    }

    pub(crate) fn record_version_mismatch(&self, identity: &str) {
        self.version_mismatch_total.fetch_add(1, Ordering::Relaxed);
        if let Some(counter) = self.version_mismatch_by_identity.get(identity) {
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
        }
    }

    pub(crate) fn render(&self, inflight_bytes: usize) -> String {
        let snapshot = self.snapshot(inflight_bytes);
        let mut output = String::new();
        render_by_identity(&mut output, "kxed_event_drop_total", &self.drop_by_identity);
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
        let _ = writeln!(output, "# TYPE kxed_event_wire_reject_total counter");
        let _ = writeln!(
            output,
            "kxed_event_wire_reject_total {}",
            snapshot.wire_reject_total
        );
        render_by_identity(
            &mut output,
            "kxed_event_version_mismatch_total",
            &self.version_mismatch_by_identity,
        );
        output
    }

    fn record_drop(&self, identity: &str, deliveries: u64) {
        self.drop_total.fetch_add(deliveries, Ordering::Relaxed);
        if let Some(counter) = self.drop_by_identity.get(identity) {
            counter.fetch_add(deliveries, Ordering::Relaxed);
        }
    }
}

/// 只渲染本机注册过的 identity，且计数为 0 的行也保留：曲线从 0 抬起来
/// 才是可观测的信号，例如滚动升级期的 version mismatch 或某个慢 subscriber 开始丢弃。
fn render_by_identity(
    output: &mut String,
    name: &str,
    counters: &HashMap<&'static str, AtomicU64>,
) {
    let _ = writeln!(output, "# TYPE {name} counter");
    for (identity, counter) in counters {
        let _ = writeln!(
            output,
            "{name}{{identity=\"{identity}\"}} {}",
            counter.load(Ordering::Relaxed)
        );
    }
}
