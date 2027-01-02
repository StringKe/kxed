use kxed_bench::histogram::Histogram;
use kxed_bench::process::{Usage, usage};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub(crate) type LoadFuture = Pin<Box<dyn Future<Output = Result<Outcome, String>> + Send>>;

pub(crate) enum Outcome {
    Accepted,
    Rejected,
}

/// 超限合同：有界拒绝，窗口内必须看到拒绝。有界排队的边界（L28）需要多进程，不在本工具内。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Overflow {
    Rejects,
    /// 没有拒绝合同的持续写入，只验证接纳、内存、fd、p99 与恢复。
    Unbounded,
}

pub(crate) struct Plan {
    pub concurrency: usize,
    pub p99_limit: Duration,
    pub overflow: Overflow,
}

/// 内存随分配器回收周期起伏超过 60s 的驱动（L5 与 L15 的 180s 采样都在 1 到 2 分钟内回落到底），60s 窗口的两半比较会把上升段误判为增长，这些驱动至少跑 180s。
pub(crate) fn long_cycle(window: Duration) -> Duration {
    window.max(Duration::from_secs(180))
}

const MEMORY_SLACK_BYTES: u64 = 8 * 1024 * 1024;
const FD_SLACK: u64 = 16;
const DRAIN_LIMIT: Duration = Duration::from_secs(30);
const RECOVERY: Duration = Duration::from_secs(3);
const PROBE_LIMIT: Duration = Duration::from_secs(10);

pub(crate) struct Measured {
    accepted: u64,
    rejected: u64,
    p50: Duration,
    p99: Duration,
    p999: Duration,
    baseline: Usage,
    early: Usage,
    late: Usage,
    quarter_medians: [u64; 4],
    after: Usage,
    failures: Vec<String>,
}

/// 驱动的结局：环境达不到边界的前提时记 UNKNOWN，不把环境过慢判成负载窗口内的 FAIL。
pub(crate) enum Report {
    Measured(Measured),
    Unknown(String),
}

impl Report {
    pub fn print(&self, name: &str) {
        let report = match self {
            Self::Measured(report) => report,
            Self::Unknown(reason) => return println!("SAT {name} UNKNOWN setup: {reason}"),
        };
        let verdict = if report.failures.is_empty() {
            "PASS"
        } else {
            "FAIL"
        };
        let [q1, q2, q3, q4] = report.quarter_medians;
        println!(
            "SAT {name} accepted={} rejected={} p50_us={} p99_us={} p999_us={} mem_base={} mem_early_max={} mem_late_max={} mem_quarter_medians={q1}/{q2}/{q3}/{q4} mem_after={} fd_base={} fd_early_max={} fd_late_max={} fd_after={} result={verdict}",
            report.accepted,
            report.rejected,
            report.p50.as_micros(),
            report.p99.as_micros(),
            report.p999.as_micros(),
            report.baseline.memory_bytes,
            report.early.memory_bytes,
            report.late.memory_bytes,
            report.after.memory_bytes,
            report.baseline.fds,
            report.early.fds,
            report.late.fds,
            report.after.fds,
        );
        for failure in &report.failures {
            println!("SAT {name} FAIL {failure}");
        }
    }

    pub fn passed(&self) -> bool {
        matches!(self, Self::Measured(report) if report.failures.is_empty())
    }
}

/// 以 `plan.concurrency` 个并发循环持续施加超限负载 `window`，每秒采样 RSS 与 fd；撤负载后探测恢复。
pub(crate) fn saturate<L, P>(
    window: Duration,
    plan: Plan,
    load: L,
    probe: P,
) -> impl Future<Output = Result<Report, String>>
where
    L: Fn() -> LoadFuture + Send + Sync + 'static,
    P: Future<Output = Result<(), String>>,
{
    saturate_then(window, plan, load, || {}, probe)
}

/// `release` 在负载排空后、恢复采样前运行，归还驱动自己持有的资源（如客户端 keep-alive 池），让 fd 回落只反映被测进程侧的释放。
pub(crate) fn saturate_then<L, R, P>(
    window: Duration,
    plan: Plan,
    load: L,
    release: R,
    probe: P,
) -> impl Future<Output = Result<Report, String>>
where
    L: Fn() -> LoadFuture + Send + Sync + 'static,
    R: FnOnce(),
    P: Future<Output = Result<(), String>>,
{
    Box::pin(saturate_then_inner(
        window,
        plan,
        load,
        release,
        Box::pin(probe),
    ))
}

async fn saturate_then_inner<L, R, P>(
    window: Duration,
    plan: Plan,
    load: L,
    release: R,
    probe: P,
) -> Result<Report, String>
where
    L: Fn() -> LoadFuture + Send + Sync + 'static,
    R: FnOnce(),
    P: Future<Output = Result<(), String>>,
{
    tokio::time::sleep(Duration::from_secs(1)).await;
    let baseline = usage()?;
    let load = Arc::new(load);
    let histogram = Arc::new(Histogram::new());
    let stop = Arc::new(AtomicBool::new(false));
    let counts = Arc::new([AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)]);
    let unexpected = Arc::new(std::sync::Mutex::new(None::<String>));
    let mut workers = Vec::with_capacity(plan.concurrency);
    for _ in 0..plan.concurrency {
        let (load, histogram, stop, counts, unexpected) = (
            load.clone(),
            histogram.clone(),
            stop.clone(),
            counts.clone(),
            unexpected.clone(),
        );
        workers.push(tokio::spawn(async move {
            while !stop.load(Ordering::Relaxed) {
                let started = Instant::now();
                let outcome = load().await;
                histogram.record(started.elapsed());
                let slot = match outcome {
                    Ok(Outcome::Accepted) => 0,
                    Ok(Outcome::Rejected) => 1,
                    Err(error) => {
                        unexpected
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner())
                            .get_or_insert(error);
                        2
                    }
                };
                counts[slot].fetch_add(1, Ordering::Relaxed);
                // 有界拒绝与错误常常同步返回、没有 await 点，不让出就占满 worker，采样 tick、stop 与被测的后台任务都排不上。
                match slot {
                    1 => tokio::task::yield_now().await,
                    2 => tokio::time::sleep(Duration::from_millis(1)).await,
                    _ => {}
                }
            }
        }));
    }
    let seconds = window.as_secs().max(2) as usize;
    let mut samples = Vec::with_capacity(seconds);
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.tick().await;
    let trace = std::env::var_os("KXED_BENCH_SATURATE_TRACE").is_some();
    for second in 0..seconds {
        tick.tick().await;
        let sample = usage()?;
        if trace {
            let [accepted, rejected, _] =
                [0, 1, 2].map(|slot| counts[slot].load(Ordering::Relaxed));
            eprintln!(
                "TRACE t={second} mem={} fds={} accepted={accepted} rejected={rejected}",
                sample.memory_bytes, sample.fds
            );
        }
        samples.push(sample);
    }
    stop.store(true, Ordering::Relaxed);
    let mut failures = Vec::new();
    let drained = tokio::time::timeout(DRAIN_LIMIT, futures_util::future::join_all(workers)).await;
    if drained.is_err() {
        failures.push(format!(
            "load did not drain within {DRAIN_LIMIT:?} after the window"
        ));
    }
    release();
    tokio::time::sleep(RECOVERY).await;
    let after = usage()?;
    match tokio::time::timeout(PROBE_LIMIT, probe).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => failures.push(format!("recovery probe failed: {error}")),
        Err(_) => failures.push(format!("recovery probe exceeded {PROBE_LIMIT:?}")),
    }

    let half = samples.len() / 2;
    let early = peak(&samples[..half]);
    let late = peak(&samples[half..]);
    let quarter_medians = quarter_medians(&samples);
    let [accepted, rejected, errors] = [0, 1, 2].map(|slot| counts[slot].load(Ordering::Relaxed));
    if errors > 0 {
        let first = unexpected
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
            .unwrap_or_default();
        failures.push(format!("{errors} unexpected load errors, first: {first}"));
    }
    if accepted == 0 {
        failures.push("no operation was accepted while saturated".into());
    }
    if plan.overflow == Overflow::Rejects && rejected == 0 {
        failures.push("the load never crossed the limit".into());
    }
    if still_growing(quarter_medians) {
        failures
            .push("process memory kept growing through the last two quarters of the window".into());
    }
    if late.fds > early.fds + FD_SLACK {
        failures.push("open descriptors kept growing in the second half of the window".into());
    }
    if after.fds > baseline.fds + FD_SLACK {
        failures.push("open descriptors did not return to the baseline after the load".into());
    }
    let p99 = histogram.quantile(0.99);
    if p99 > plan.p99_limit {
        failures.push(format!("p99 {p99:?} exceeded {:?}", plan.p99_limit));
    }
    Ok(Report::Measured(Measured {
        accepted,
        rejected,
        p50: histogram.quantile(0.5),
        p99,
        p999: histogram.quantile(0.999),
        baseline,
        early,
        late,
        quarter_medians,
        after,
        failures,
    }))
}

fn quarter_medians(samples: &[Usage]) -> [u64; 4] {
    let memory: Vec<u64> = samples.iter().map(|sample| sample.memory_bytes).collect();
    let quarter = memory.len() / 4;
    std::array::from_fn(|index| {
        let end = if index == 3 {
            memory.len()
        } else {
            (index + 1) * quarter
        };
        let mut part = memory[index * quarter..end].to_vec();
        part.sort_unstable();
        part.get(part.len() / 2).copied().unwrap_or(0)
    })
}

/// 积压更深时在途值更多，内存会一次性抬到更高的平台；只有后两段都比各自前一段再高出余量才是持续增长。
/// 分配器瞬时尖峰会让峰值来回跳动（L5 180s 内 8M 到 270M 无趋势），所以比较各段中位数。
fn still_growing(medians: [u64; 4]) -> bool {
    let grew = |before: u64, after: u64| after > before + (before / 20).max(MEMORY_SLACK_BYTES);
    grew(medians[1], medians[2]) && grew(medians[2], medians[3])
}

fn peak(samples: &[Usage]) -> Usage {
    Usage {
        memory_bytes: samples
            .iter()
            .map(|sample| sample.memory_bytes)
            .max()
            .unwrap_or(0),
        fds: samples.iter().map(|sample| sample.fds).max().unwrap_or(0),
        threads: samples
            .iter()
            .map(|sample| sample.threads)
            .max()
            .unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::{Usage, quarter_medians, still_growing};

    const MIB: u64 = 1024 * 1024;

    fn grows(memory_mib: impl IntoIterator<Item = u64>) -> bool {
        let samples: Vec<Usage> = memory_mib
            .into_iter()
            .map(|mib| Usage {
                memory_bytes: mib * MIB,
                fds: 10,
                threads: 4,
            })
            .collect();
        still_growing(quarter_medians(&samples))
    }

    #[test]
    fn only_memory_that_keeps_climbing_through_the_last_quarters_counts_as_growth() {
        assert!(!grows((0..60).map(|second| 110 + second % 3)));
        assert!(!grows((0..60).map(|second| if second < 20 {
            110
        } else {
            140
        })));
        assert!(grows((0..60).map(|second| 100 + second * 2)));
    }
}
