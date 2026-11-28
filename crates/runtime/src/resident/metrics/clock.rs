//! 业务回调的在途数与累计耗时：慢但成功的回调不出现在任何结局计数里，只能从这两项上看出来。

use super::help::write_header;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::time::Instant;

#[derive(Default)]
pub(crate) struct PhaseClock {
    pub(super) in_flight: AtomicU64,
    pub(super) nanos: AtomicU64,
}

/// 一次回调从开始到结束或被取消的在途标记；Drop 时累加耗时，被取消或 abort 的回调同样计入。
pub(crate) struct PhaseTimer<'a> {
    clock: &'a PhaseClock,
    started: Instant,
}

impl PhaseClock {
    pub(super) fn start(&self) -> PhaseTimer<'_> {
        self.in_flight.fetch_add(1, Ordering::Relaxed);
        PhaseTimer {
            clock: self,
            started: Instant::now(),
        }
    }

    pub(super) fn in_flight(&self) -> u64 {
        self.in_flight.load(Ordering::Relaxed)
    }

    pub(super) fn nanos(&self) -> u64 {
        self.nanos.load(Ordering::Relaxed)
    }

    fn seconds(&self) -> f64 {
        self.nanos() as f64 / 1e9
    }
}

impl PhaseTimer<'_> {
    /// 回调期限从同一时刻起算，热路径上少读一次时钟。
    pub(crate) fn started(&self) -> Instant {
        self.started
    }
}

impl Drop for PhaseTimer<'_> {
    fn drop(&mut self) {
        let nanos = u64::try_from(self.started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.clock.nanos.fetch_add(nanos, Ordering::Relaxed);
        self.clock.in_flight.fetch_sub(1, Ordering::Relaxed);
    }
}

/// 写出 `{prefix}_in_flight` gauge 与 `{prefix}_seconds_total` counter。
pub(super) fn write_clock(output: &mut String, prefix: &str, clock: &PhaseClock) {
    write_header(output, &format!("{prefix}_in_flight"), "gauge");
    let _ = writeln!(output, "{prefix}_in_flight {}", clock.in_flight());
    write_header(output, &format!("{prefix}_seconds_total"), "counter");
    let _ = writeln!(output, "{prefix}_seconds_total {}", clock.seconds());
}

/// 同一对指标按 `label` 分行，每个指标只写一组 `# HELP` 与 `# TYPE`。
pub(super) fn write_labeled_clocks(
    output: &mut String,
    prefix: &str,
    label: &str,
    values: &[&str],
    clocks: &[PhaseClock],
) {
    write_header(output, &format!("{prefix}_in_flight"), "gauge");
    for (value, clock) in values.iter().zip(clocks) {
        let _ = writeln!(
            output,
            "{prefix}_in_flight{{{label}=\"{value}\"}} {}",
            clock.in_flight()
        );
    }
    write_header(output, &format!("{prefix}_seconds_total"), "counter");
    for (value, clock) in values.iter().zip(clocks) {
        let _ = writeln!(
            output,
            "{prefix}_seconds_total{{{label}=\"{value}\"}} {}",
            clock.seconds()
        );
    }
}
