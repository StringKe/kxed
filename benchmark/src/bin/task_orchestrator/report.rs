use super::resources::Sample;
use super::workload::{Measurement, PARTITIONS};
use std::collections::{BTreeMap, BTreeSet};

pub struct Summary {
    pub normal: f64,
    pub map_reduce: f64,
}

pub fn verify(
    measurement: &Measurement,
    count: u64,
    checksum: u64,
    pids: &BTreeSet<u32>,
    required: &BTreeSet<u32>,
) -> Result<(), String> {
    let actual: BTreeSet<_> = measurement.workers.keys().copied().collect();
    if measurement.completed != count
        || measurement.workers.values().sum::<u64>() != count
        || measurement.checksum != checksum
        || measurement.workers.values().any(|count| *count == 0)
        || !actual.is_subset(pids)
        || !required.is_subset(&actual)
    {
        return Err(format!(
            "Task completion proof differed: count={}, checksum={:016x}, workers={:?}, known workers={pids:?}, required workers={required:?}",
            measurement.completed, measurement.checksum, measurement.workers,
        ));
    }
    if !measurement.elapsed_seconds.is_finite()
        || measurement.elapsed_seconds <= 0.0
        || measurement.latencies_micros.is_empty()
    {
        return Err("Task measurement omitted elapsed time or result latencies".into());
    }
    Ok(())
}

pub fn print(
    nodes: usize,
    repetition: usize,
    mode: &str,
    measurement: &Measurement,
    before: &[Sample],
    after: &[Sample],
) -> Result<f64, String> {
    if mode == "normal" && measurement.phases.len() as u64 != measurement.completed {
        return Err("Task phase timings omitted a completed computation".into());
    }
    if before.len() != nodes || after.len() != nodes {
        return Err("Task resource samples omitted a process".into());
    }
    let mut cpu_micros = 0;
    let mut rss = BTreeMap::new();
    for (before, after) in before.iter().zip(after) {
        if before.pid != after.pid {
            return Err("Task resource sample changed process".into());
        }
        cpu_micros += after
            .cpu_micros
            .checked_sub(before.cpu_micros)
            .ok_or("Task process CPU time moved backward")?;
        rss.insert(after.pid, after.peak_rss_bytes);
    }
    let rate = PARTITIONS as f64 / measurement.elapsed_seconds;
    let mut latencies = measurement.latencies_micros.clone();
    latencies.sort_unstable();
    let phases: BTreeMap<_, _> = [
        "admission",
        "submit_to_handler",
        "handler",
        "result_visibility",
    ]
    .into_iter()
    .enumerate()
    .map(|(index, name)| {
        let mut values: Vec<_> = measurement
            .phases
            .iter()
            .map(|phase| phase[index])
            .collect();
        values.sort_unstable();
        let summary =
            (!values.is_empty()).then(|| [percentile(&values, 50), percentile(&values, 95)]);
        (name, summary)
    })
    .collect();
    println!(
        "TASK_SAMPLE {}",
        kxed::serde_json::json!({
            "n": nodes, "repetition": repetition, "mode": mode,
            "completed": measurement.completed,
            "checksum": format!("{:016x}", measurement.checksum),
            "workers": measurement.workers,
            "elapsed_seconds": measurement.elapsed_seconds,
            "completed_per_second": rate,
            "result_p50_us": percentile(&latencies, 50),
            "result_p95_us": percentile(&latencies, 95),
            "phase_p50_p95_us": phases,
            "cpu_seconds": cpu_micros as f64 / 1e6,
            "process_peak_rss_bytes": rss,
            "storage_errors": 0,
            "execution_gauges": 0,
        })
    );
    Ok(rate)
}

pub fn summarize(
    nodes: usize,
    normal: &mut [f64],
    graph: &mut [f64],
    baseline: Option<&Summary>,
) -> Summary {
    normal.sort_by(f64::total_cmp);
    graph.sort_by(f64::total_cmp);
    let summary = Summary {
        normal: normal[normal.len() / 2],
        map_reduce: graph[graph.len() / 2],
    };
    let reference = baseline.unwrap_or(&summary);
    println!(
        "TASK_SCALE {}",
        kxed::serde_json::json!({
            "n": nodes,
            "normal_median_per_second": summary.normal,
            "map_reduce_median_partitions_per_second": summary.map_reduce,
            "normal_speedup": summary.normal / reference.normal,
            "map_reduce_speedup": summary.map_reduce / reference.map_reduce,
        })
    );
    summary
}

fn percentile(values: &[u64], percentile: usize) -> u64 {
    values[(values.len() * percentile).div_ceil(100) - 1]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn added_instances_must_work_even_when_the_submitter_only_drives_requests() {
        let mut measurement = Measurement {
            elapsed_seconds: 1.0,
            latencies_micros: vec![10, 20],
            completed: 2,
            checksum: 7,
            workers: BTreeMap::from([(11, 2)]),
            phases: Vec::new(),
        };
        let pids = BTreeSet::from([11, 12]);
        let added = BTreeSet::from([12]);
        assert!(verify(&measurement, 2, 7, &pids, &added).is_err());
        assert!(verify(&measurement, 2, 7, &pids, &BTreeSet::new()).is_ok());
        measurement.workers = BTreeMap::from([(12, 2)]);
        assert!(verify(&measurement, 2, 7, &pids, &added).is_ok());
        assert!(verify(&measurement, 2, 7, &pids, &pids).is_err());
        measurement.workers = BTreeMap::from([(11, 1), (12, 1)]);
        assert!(verify(&measurement, 2, 7, &pids, &added).is_ok());
        measurement.workers = BTreeMap::from([(11, 2), (12, 0)]);
        assert!(verify(&measurement, 2, 7, &pids, &added).is_err());
        measurement.workers = BTreeMap::from([(11, 1), (99, 1)]);
        assert!(verify(&measurement, 2, 7, &pids, &added).is_err());
        measurement.checksum = 8;
        assert!(verify(&measurement, 2, 7, &pids, &BTreeSet::new()).is_err());
    }
}
