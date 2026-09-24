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
    coordinators: &BTreeSet<u32>,
) -> Result<(), String> {
    let actual: BTreeSet<_> = measurement.workers.keys().copied().collect();
    let participants = actual.union(coordinators).copied().collect();
    if measurement.completed != count
        || measurement.workers.values().sum::<u64>() != count
        || measurement.checksum != checksum
        || measurement.workers.values().any(|count| *count == 0)
        || !actual.is_subset(pids)
        || !coordinators.is_subset(pids)
        || !required.is_subset(&participants)
    {
        return Err(format!(
            "Task completion proof differed: count={}, checksum={:016x}, workers={:?}, coordinators={coordinators:?}, known workers={pids:?}, required workers={required:?}",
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

pub fn completed_coordinators(
    before: &[Sample],
    after: &[Sample],
    expected: u64,
) -> Result<BTreeSet<u32>, String> {
    if before.len() != after.len() {
        return Err("Task coordinator proof omitted a process".into());
    }
    let mut total = 0;
    let mut coordinators = BTreeSet::new();
    for (before, after) in before.iter().zip(after) {
        if before.process.pid != after.process.pid {
            return Err("Task coordinator sample changed process".into());
        }
        let delta = mode_delta(&before.succeeded, &after.succeeded)?;
        let completed = *delta
            .get("map_reduce")
            .ok_or("missing MapReduce completion counter")?;
        total += completed;
        if completed > 0 {
            coordinators.insert(after.process.pid);
        }
    }
    if total != expected {
        return Err(format!(
            "Task coordinator completed {total} roots, expected {expected}"
        ));
    }
    Ok(coordinators)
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
    let mut started = BTreeMap::new();
    let mut succeeded = BTreeMap::new();
    let mut graph_phase_seconds = BTreeMap::<String, f64>::new();
    let mut graph_phase_observations = BTreeMap::<String, u64>::new();
    for (before, after) in before.iter().zip(after) {
        if before.process.pid != after.process.pid {
            return Err("Task resource sample changed process".into());
        }
        cpu_micros += after
            .process
            .cpu_micros
            .checked_sub(before.process.cpu_micros)
            .ok_or("Task process CPU time moved backward")?;
        rss.insert(after.process.pid, after.process.peak_rss_bytes);
        started.insert(
            after.process.pid,
            mode_delta(&before.started, &after.started)?,
        );
        succeeded.insert(
            after.process.pid,
            mode_delta(&before.succeeded, &after.succeeded)?,
        );
        for (phase, seconds) in &after.graph_phase_seconds {
            let previous = before
                .graph_phase_seconds
                .get(phase)
                .ok_or("graph phase duration omitted from initial sample")?;
            if seconds < previous {
                return Err("graph phase duration moved backward".into());
            }
            *graph_phase_seconds.entry(phase.clone()).or_default() += seconds - previous;
        }
        for (phase, count) in &after.graph_phase_observations {
            let previous = before
                .graph_phase_observations
                .get(phase)
                .ok_or("graph phase count omitted from initial sample")?;
            *graph_phase_observations.entry(phase.clone()).or_default() += count
                .checked_sub(*previous)
                .ok_or("graph phase count moved backward")?;
        }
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
            "process_started": started,
            "process_succeeded": succeeded,
            "graph_phase_seconds": graph_phase_seconds,
            "graph_phase_observations": graph_phase_observations,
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
            "baseline_nodes": if baseline.is_some() { 1 } else { nodes },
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

fn mode_delta<'a>(
    before: &BTreeMap<String, u64>,
    after: &'a BTreeMap<String, u64>,
) -> Result<BTreeMap<&'a str, u64>, String> {
    after
        .iter()
        .map(|(mode, count)| {
            count
                .checked_sub(*before.get(mode).ok_or("missing Task mode counter")?)
                .map(|count| (mode.as_str(), count))
                .ok_or("Task mode counter moved backward".to_owned())
        })
        .collect()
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
        let coordinators = BTreeSet::new();
        assert!(verify(&measurement, 2, 7, &pids, &added, &coordinators).is_err());
        assert!(verify(&measurement, 2, 7, &pids, &BTreeSet::new(), &coordinators).is_ok());
        measurement.workers = BTreeMap::from([(12, 2)]);
        assert!(verify(&measurement, 2, 7, &pids, &added, &coordinators).is_ok());
        assert!(verify(&measurement, 2, 7, &pids, &pids, &coordinators).is_err());
        measurement.workers = BTreeMap::from([(11, 1), (12, 1)]);
        assert!(verify(&measurement, 2, 7, &pids, &added, &coordinators).is_ok());
        measurement.workers = BTreeMap::from([(11, 2), (12, 0)]);
        assert!(verify(&measurement, 2, 7, &pids, &added, &coordinators).is_err());
        measurement.workers = BTreeMap::from([(11, 1), (99, 1)]);
        assert!(verify(&measurement, 2, 7, &pids, &added, &coordinators).is_err());
        measurement.checksum = 8;
        assert!(verify(&measurement, 2, 7, &pids, &BTreeSet::new(), &coordinators).is_err());
    }

    #[test]
    fn completed_roots_prove_participation_without_inflating_child_completion() {
        let before = [sample(11, 0, 0), sample(12, 0, 0)];
        let after = [sample(11, 0, 0), sample(12, 16, 16)];
        let coordinators = completed_coordinators(&before, &after, 16).unwrap();
        assert_eq!(coordinators, BTreeSet::from([12]));
        let mut measurement = Measurement {
            elapsed_seconds: 1.0,
            latencies_micros: vec![10, 20],
            completed: 2,
            checksum: 7,
            workers: BTreeMap::from([(11, 2)]),
            phases: Vec::new(),
        };
        let pids = BTreeSet::from([11, 12, 13]);
        assert!(verify(
            &measurement,
            2,
            7,
            &pids,
            &BTreeSet::from([12]),
            &coordinators
        )
        .is_ok());
        assert!(verify(&measurement, 2, 7, &pids, &pids, &coordinators).is_err());
        assert!(verify(
            &measurement,
            2,
            7,
            &BTreeSet::from([11]),
            &BTreeSet::new(),
            &coordinators
        )
        .is_err());
        measurement.completed = 18;
        assert!(verify(
            &measurement,
            2,
            7,
            &pids,
            &BTreeSet::from([12]),
            &coordinators
        )
        .is_err());
        assert!(completed_coordinators(&before, &after, 0).is_err());
        assert!(completed_coordinators(&after, &before, 0).is_err());
        assert!(
            completed_coordinators(&before, &[sample(11, 0, 0), sample(12, 16, 0)], 16).is_err()
        );
    }

    fn sample(pid: u32, started: u64, succeeded: u64) -> Sample {
        Sample {
            process: kxed_bench::resources::Sample {
                pid,
                cpu_micros: 0,
                peak_rss_bytes: 0,
            },
            started: BTreeMap::from([("map_reduce".to_owned(), started)]),
            succeeded: BTreeMap::from([("map_reduce".to_owned(), succeeded)]),
            graph_phase_seconds: BTreeMap::new(),
            graph_phase_observations: BTreeMap::new(),
        }
    }
}
