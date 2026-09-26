use super::run::WindowSample;
use super::{partitions, Completed, Sustained};
use crate::report::mode_delta;
use crate::resources::Sample;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroUsize;

/// 每个进程在窗口内完成的分区数。Normal 按窗口内观察到的已校验结果计数；MapReduce 的
/// root 同步推进、成批完成，按 root 计数会随窗口边界整批跳变，所以取各进程 child 成功数在窗口开闭时刻的差。
pub fn window_partitions(
    mode: &str,
    measurement: &Sustained,
    samples: &[(WindowSample, WindowSample)],
) -> Result<BTreeMap<u32, u64>, String> {
    let mut workers = BTreeMap::<u32, u64>::new();
    if partitions(mode) == 1 {
        for result in measurement.results.iter().filter(|result| result.in_window) {
            for (pid, count) in &result.workers {
                *workers.entry(*pid).or_default() += count;
            }
        }
        return Ok(workers);
    }
    for (before, after) in samples {
        let completed = after
            .normal_succeeded
            .checked_sub(before.normal_succeeded)
            .ok_or("Task success count moved backward")?;
        if completed != 0 {
            workers.insert(after.process.pid, completed);
        }
    }
    Ok(workers)
}

/// 控制器侧的期望结果缓存。稳态模式的提交数随吞吐变化，只在数量增长时补算，
/// 且在两次测量之间计算，不与被测进程争用 CPU。
#[derive(Default)]
pub struct Expected(Vec<u64>);

impl Expected {
    fn ensure(&mut self, count: u64) {
        let start = self.0.len() as u64;
        if count <= start {
            return;
        }
        let threads = std::thread::available_parallelism().map_or(1, NonZeroUsize::get) as u64;
        let chunk = (count - start).div_ceil(threads);
        let parts: Vec<Vec<u64>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..threads)
                .map(|thread| {
                    let from = (start + thread * chunk).min(count);
                    let to = (from + chunk).min(count);
                    scope.spawn(move || {
                        (from..to)
                            .map(kxed_bench::cpu::expected)
                            .collect::<Vec<u64>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("expected-value worker"))
                .collect()
        });
        for part in parts {
            self.0.extend(part);
        }
    }

    fn sum(&self, first: u64, count: u64) -> u64 {
        self.0[first as usize..(first + count) as usize]
            .iter()
            .fold(0_u64, |sum, value| sum.wrapping_add(*value))
    }
}

/// 每个已提交任务恰好出现一次、结果逐个等于期望值，参与规则与固定批次模式相同。
pub fn verify(
    mode: &str,
    measurement: &Sustained,
    window_completed: u64,
    expected: &mut Expected,
    pids: &BTreeSet<u32>,
    required: &BTreeSet<u32>,
    coordinators: &BTreeSet<u32>,
) -> Result<(), String> {
    let partitions = partitions(mode);
    let submitted = usize::try_from(measurement.submitted).map_err(|_| "submission overflow")?;
    if measurement.results.len() != submitted || submitted == 0 {
        return Err(format!(
            "{mode} drained {} of {submitted} submitted tasks",
            measurement.results.len()
        ));
    }
    expected.ensure(measurement.submitted * partitions);
    let mut seen = vec![false; submitted];
    let mut workers = BTreeMap::<u32, u64>::new();
    for result in &measurement.results {
        let slot = usize::try_from(result.sequence)
            .ok()
            .and_then(|index| seen.get_mut(index))
            .ok_or_else(|| format!("{mode} returned unknown task {}", result.sequence))?;
        if std::mem::replace(slot, true) {
            return Err(format!("{mode} returned task {} twice", result.sequence));
        }
        let want = expected.sum(result.sequence * partitions, partitions);
        let counted: u64 = result.workers.iter().map(|(_, count)| *count).sum();
        if result.value != want
            || counted != partitions
            || result
                .workers
                .iter()
                .any(|(pid, count)| *count == 0 || !pids.contains(pid))
        {
            return Err(format!(
                "{mode} task {} result differed: value={:016x}, expected={want:016x}, workers={:?}, known workers={pids:?}",
                result.sequence, result.value, result.workers
            ));
        }
        for (pid, count) in &result.workers {
            *workers.entry(*pid).or_default() += count;
        }
    }
    let participants: BTreeSet<_> = workers.keys().chain(coordinators).copied().collect();
    if !coordinators.is_subset(pids) || !required.is_subset(&participants) {
        return Err(format!(
            "{mode} participation differed: workers={workers:?}, coordinators={coordinators:?}, required workers={required:?}"
        ));
    }
    let valid = |seconds: f64| seconds.is_finite() && seconds >= 0.0;
    if window_completed == 0
        || !valid(measurement.warmup_seconds)
        || !valid(measurement.drain_seconds)
        || !valid(measurement.window_seconds)
        || measurement.window_seconds == 0.0
    {
        return Err(format!("{mode} measurement window completed no task"));
    }
    Ok(())
}

/// MapReduce 的 root 延迟取全部已排空 root，窗口内可能只有一批甚至没有 root 完成。
pub fn print(
    nodes: usize,
    repetition: usize,
    mode: &str,
    measurement: &Sustained,
    cpu: &[(WindowSample, WindowSample)],
    before: &[Sample],
    after: &[Sample],
) -> Result<f64, String> {
    if cpu.len() != nodes || before.len() != nodes || after.len() != nodes {
        return Err("sustained Task samples omitted a process".into());
    }
    let partitions = partitions(mode);
    let window: Vec<&Completed> = measurement
        .results
        .iter()
        .filter(|result| result.in_window)
        .collect();
    let window_workers = window_partitions(mode, measurement, cpu)?;
    let completed: u64 = window_workers.values().sum();
    let rate = completed as f64 / measurement.window_seconds;
    let mut latencies: Vec<_> = if partitions == 1 {
        window.iter().map(|result| result.latency_micros).collect()
    } else {
        measurement
            .results
            .iter()
            .map(|result| result.latency_micros)
            .collect()
    };
    latencies.sort_unstable();
    let mut cpu_micros = 0;
    for (start, end) in cpu {
        cpu_micros += end
            .process
            .cpu_micros
            .checked_sub(start.process.cpu_micros)
            .ok_or("Task process CPU time moved backward")?;
    }
    let mut started = BTreeMap::new();
    let mut succeeded = BTreeMap::new();
    for (before, after) in before.iter().zip(after) {
        started.insert(
            after.process.pid,
            mode_delta(&before.started, &after.started)?,
        );
        succeeded.insert(
            after.process.pid,
            mode_delta(&before.succeeded, &after.succeeded)?,
        );
    }
    let percentile = |percent: usize| {
        kxed_bench::nearest_rank(&latencies, percent)
            .ok_or("Task sustained window has no result latency")
    };
    let (result_p50, result_p95) = (percentile(50)?, percentile(95)?);
    println!(
        "TASK_SUSTAINED {}",
        kxed::serde_json::json!({
            "n": nodes, "repetition": repetition, "mode": mode,
            "in_flight_window": if partitions == 1 { crate::workload::IN_FLIGHT } else { crate::workload::ROOTS as usize },
            "warmup_seconds": measurement.warmup_seconds,
            "window_seconds": measurement.window_seconds,
            "drain_seconds": measurement.drain_seconds,
            "submitted": measurement.submitted,
            "submitted_partitions": measurement.submitted * partitions,
            "window_completed": window.len(),
            "window_partitions": completed,
            "completed_per_second": rate,
            "result_p50_us": result_p50,
            "result_p95_us": result_p95,
            "cpu_seconds": cpu_micros as f64 / 1e6,
            "cpu_percent": cpu_micros as f64 / 10_000.0 / measurement.window_seconds,
            "window_workers": window_workers,
            "process_started": started,
            "process_succeeded": succeeded,
            "storage_errors": 0,
            "execution_gauges": 0,
        })
    );
    Ok(rate)
}
