use super::process::Node;
use super::protocol::{Command, Measurement, Mode, Observation, Reply};
use futures_util::future::try_join_all;
use kxed_bench::percentile_us;
use std::time::Instant;

/// `cpu_seconds` 汇总全部 App 进程在本次采样窗口内的 CPU 时间增量，不含控制进程。
pub struct Sample {
    pub per_second: f64,
    pub cpu_seconds: f64,
}

pub async fn run(
    nodes: &mut [Node],
    threads: usize,
    mode: Mode,
    expected: &[u64],
    compute: bool,
    repetition: usize,
) -> Result<Sample, String> {
    let before = observations(nodes, true).await?;
    let count = expected.len() as u64;
    let start = Instant::now();
    let measurements = if matches!(mode, Mode::Tokio) {
        let n = nodes.len() as u64;
        try_join_all(
            nodes
                .iter_mut()
                .enumerate()
                .map(|(index, node)| async move {
                    let first = count * index as u64 / n;
                    let end = count * (index as u64 + 1) / n;
                    let window = 64 / n as usize + usize::from(index < 64 % n as usize);
                    measure(node, mode, compute, first, end - first, window).await
                }),
        )
        .await?
    } else {
        vec![
            measure(
                nodes.last_mut().ok_or("missing source")?,
                mode,
                compute,
                0,
                count,
                64,
            )
            .await?,
        ]
    };
    let elapsed = start.elapsed().as_secs_f64();
    let after = observations(nodes, false).await?;
    let mut seen = vec![false; expected.len()];
    let mut per_node = vec![0_u64; nodes.len()];
    let mut latencies = Vec::with_capacity(expected.len());
    let mut execution_micros = 0;
    for measurement in measurements {
        if measurement.answers.len() != measurement.latency_micros.len() {
            return Err("missing call latency".into());
        }
        execution_micros = execution_micros.max(measurement.elapsed_micros);
        latencies.extend(measurement.latency_micros);
        for answer in measurement.answers {
            let sequence = usize::try_from(answer.sequence).map_err(|_| "sequence overflow")?;
            let Some(entry) = seen.get_mut(sequence) else {
                return Err("out of range result".into());
            };
            if *entry || expected[sequence] != answer.value {
                return Err("duplicate or invalid computation".into());
            }
            *entry = true;
            let owner = nodes
                .iter()
                .position(|node| node.pid == answer.pid)
                .ok_or("foreign worker result")?;
            per_node[owner] += 1;
        }
    }
    if seen.iter().any(|done| !done)
        || after
            .iter()
            .zip(&per_node)
            .any(|(report, count)| report.completed != *count)
    {
        return Err("incomplete execution or worker accounting mismatch".into());
    }
    let mut cpu_seconds = 0.0;
    let mut peak_rss_bytes = 0_u64;
    let mut workers = Vec::new();
    for (index, (before, after)) in before.into_iter().zip(after).enumerate() {
        if before.resources.pid != nodes[index].pid || after.resources.pid != nodes[index].pid {
            return Err("resource report identity mismatch".into());
        }
        let cpu = after
            .resources
            .cpu_micros
            .checked_sub(before.resources.cpu_micros)
            .ok_or("CPU counter regressed")? as f64
            / 1_000_000.0;
        cpu_seconds += cpu;
        peak_rss_bytes += after.resources.peak_rss_bytes;
        workers.push(kxed::serde_json::json!({"pid": nodes[index].pid, "completed": per_node[index], "cpu_seconds": cpu, "peak_rss_bytes": after.resources.peak_rss_bytes}));
    }
    let rate = count as f64 / elapsed;
    println!(
        "DISPATCH_SAMPLE {}",
        kxed::serde_json::json!({
            "nodes": nodes.len(), "threads_per_app": threads, "mode": mode, "compute": compute,
            "repetition": repetition, "completed": count, "window": 64, "elapsed_seconds": elapsed,
            "worker_execution_seconds": execution_micros as f64 / 1_000_000.0,
            "per_second": rate, "cpu_seconds": cpu_seconds, "peak_rss_bytes": peak_rss_bytes,
            "p50_us": percentile_us(&mut latencies, 0.50), "p95_us": percentile_us(&mut latencies, 0.95),
            "p99_us": percentile_us(&mut latencies, 0.99), "workers": workers,
        })
    );
    Ok(Sample {
        per_second: rate,
        cpu_seconds,
    })
}

async fn measure(
    node: &mut Node,
    mode: Mode,
    compute: bool,
    first: u64,
    count: u64,
    window: usize,
) -> Result<Measurement, String> {
    match node
        .request(&Command::Run {
            mode,
            compute,
            first,
            count,
            window,
        })
        .await?
    {
        Reply::Measured(measurement) => Ok(measurement),
        reply => Err(format!("missing measurement: {reply:?}")),
    }
}

async fn observations(nodes: &mut [Node], reset: bool) -> Result<Vec<Observation>, String> {
    try_join_all(nodes.iter_mut().map(|node| async move {
        match node
            .request(if reset {
                &Command::Reset
            } else {
                &Command::Report
            })
            .await?
        {
            Reply::Observation(report) => Ok(report),
            reply => Err(format!("missing observation: {reply:?}")),
        }
    }))
    .await
}
