use super::observation::Report;
use super::process::Node;
use super::worker::Command;
use std::time::Instant;

pub const EVENTS: u32 = 65_536;
pub const LARGE_EVENTS: u32 = 8192;

pub async fn healthy(
    nodes: &mut [Node],
    run: u64,
    payload_bytes: usize,
    all_publishers: bool,
    repetition: usize,
) -> Result<f64, String> {
    let publishers = if all_publishers { nodes.len() } else { 1 };
    let batch = if all_publishers { 16 } else { 32 };
    let events = if payload_bytes == 16_384 {
        LARGE_EVENTS
    } else {
        EVENTS
    };
    let per_publisher = events / (batch * publishers as u32) * batch;
    let total = per_publisher * publishers as u32;
    reset(nodes, run, total, payload_bytes, false).await?;
    let before = reports(nodes).await?;
    let started = Instant::now();
    let mut accepted = 0;
    let mut rejected = 0;
    for offset in (0..per_publisher).step_by(batch as usize) {
        let results =
            futures_util::future::try_join_all(nodes[..publishers].iter_mut().enumerate().map(
                |(index, node)| async move {
                    node.publish(&Command::Emit {
                        run,
                        first: index as u32 * per_publisher + offset,
                        count: batch,
                        payload_bytes,
                    })
                    .await
                },
            ))
            .await?;
        for (ok, failed) in results {
            accepted += ok;
            rejected += failed;
        }
        if rejected != 0 {
            return Err(format!("healthy Event workload rejected {rejected} publishes; no retry is safe after partial fan-out"));
        }
        wait(nodes, ((offset + batch) * publishers as u32) as usize, true).await?;
    }
    let elapsed = started.elapsed().as_secs_f64();
    let after = reports(nodes).await?;
    for (old, new) in before.iter().zip(&after) {
        verify(new, total as usize)?;
        if new.counts.dropped != old.counts.dropped || new.counts.panics != old.counts.panics {
            return Err(format!(
                "healthy Event workload dropped or panicked: {:?}",
                new.counts
            ));
        }
    }
    let completed = after
        .iter()
        .map(|report| report.counts.delivered.iter().sum::<usize>())
        .sum::<usize>();
    let cpu = after
        .iter()
        .zip(&before)
        .map(|(new, old)| new.resources.cpu_micros - old.resources.cpu_micros)
        .sum::<u64>();
    let rss = after
        .iter()
        .map(|report| report.resources.peak_rss_bytes)
        .sum::<u64>();
    let mut latencies: Vec<_> = after
        .iter()
        .flat_map(|report| report.latencies.iter().copied())
        .collect();
    latencies.sort_unstable();
    let mut local = after[0].latencies.clone();
    local.sort_unstable();
    let mut remote: Vec<_> = after
        .iter()
        .skip(1)
        .flat_map(|report| report.latencies.iter().copied())
        .collect();
    remote.sort_unstable();
    let throughput = completed as f64 / elapsed;
    println!(
        "EVENT_RESULT {}",
        kxed::serde_json::json!({
            "n": nodes.len(), "publishers": publishers, "payload_bytes": payload_bytes, "repetition": repetition,
            "attempted": total, "accepted": accepted, "rejected": rejected, "callbacks": completed,
            "per_listener": after.iter().map(|report| report.counts.delivered).collect::<Vec<_>>(),
            "seconds": elapsed, "events_per_second": total as f64 / elapsed, "callbacks_per_second": throughput,
            "latency_p50_us": percentile(&latencies, 50), "latency_p95_us": percentile(&latencies, 95), "latency_p99_us": percentile(&latencies, 99),
            "publisher_p50_us": percentile(&local, 50), "remote_p50_us": percentile(&remote, 50),
            "cpu_seconds": cpu as f64 / 1_000_000.0, "cpu_percent": cpu as f64 / (elapsed * 10_000.0), "peak_rss_bytes": rss,
            "duplicates": 0, "invalid": 0, "dropped": 0,
        })
    );
    Ok(throughput)
}

pub async fn reset(
    nodes: &mut [Node],
    run: u64,
    total: u32,
    payload_bytes: usize,
    block_second: bool,
) -> Result<(), String> {
    let command = Command::Reset {
        run,
        total,
        payload_bytes,
        block_second,
    };
    futures_util::future::try_join_all(nodes.iter_mut().map(|node| node.ok(&command))).await?;
    Ok(())
}

pub async fn wait(nodes: &mut [Node], count: usize, both: bool) -> Result<(), String> {
    let command = Command::Wait {
        first: count,
        second: if both { count } else { 0 },
        settled: both,
    };
    let states =
        futures_util::future::try_join_all(nodes.iter_mut().map(|node| node.state(&command)))
            .await?;
    for state in states {
        if state.delivered[0] != count
            || (both && state.delivered[1] != count)
            || state.invalid != 0
            || state.duplicates != 0
        {
            return Err(format!("incorrect Event delivery ledger: {state:?}"));
        }
    }
    Ok(())
}

pub async fn reports(nodes: &mut [Node]) -> Result<Vec<Report>, String> {
    futures_util::future::try_join_all(nodes.iter_mut().map(Node::report)).await
}

pub fn verify(report: &Report, expected: usize) -> Result<(), String> {
    let counts = &report.counts;
    if counts.delivered != [expected; 2]
        || counts.duplicates != 0
        || counts.invalid != 0
        || counts.inflight_bytes != 0
    {
        return Err(format!(
            "Event listener ledger mismatch: expected={expected}, {counts:?}"
        ));
    }
    Ok(())
}

fn percentile(sorted: &[u64], percent: usize) -> Option<u64> {
    if sorted.is_empty() {
        None
    } else {
        Some(sorted[(sorted.len() * percent).div_ceil(100).saturating_sub(1)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::observation::Counts;
    use kxed_bench::resources::Sample;

    #[test]
    fn admission_and_total_callback_counts_cannot_hide_a_missing_listener() {
        let mut report = Report {
            counts: Counts {
                delivered: [4, 0],
                duplicates: 0,
                invalid: 0,
                faults: [0; 2],
                dropped: 0,
                item_rejects: 0,
                byte_rejects: 0,
                process_rejects: 0,
                panics: 0,
                inflight_bytes: 0,
            },
            latencies: vec![],
            resources: Sample {
                pid: 1,
                cpu_micros: 0,
                peak_rss_bytes: 0,
            },
        };
        assert!(verify(&report, 2).is_err());
        report.counts.delivered = [2; 2];
        assert!(verify(&report, 2).is_ok());
        report.counts.duplicates = 1;
        assert!(verify(&report, 2).is_err());
    }

    #[test]
    fn percentile_uses_completed_callbacks_and_keeps_empty_remote_sample_absent() {
        assert_eq!(percentile(&[], 50), None);
        assert_eq!(percentile(&[1, 2, 3, 4, 100], 95), Some(100));
        assert_eq!(percentile(&[1, 2, 3, 4], 50), Some(2));
    }
}
