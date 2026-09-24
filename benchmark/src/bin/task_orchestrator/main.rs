mod fixture;
mod process;
mod report;
mod resources;
mod worker;
mod workload;

use fixture::Fixture;
use process::Node;
use report::Summary;
use std::collections::BTreeSet;
use std::net::UdpSocket;
use std::time::Duration;

#[derive(Clone, Copy)]
struct Case {
    nodes: usize,
    repetitions: usize,
    scheduler: Option<usize>,
}

#[tokio::main(flavor = "multi_thread", worker_threads = 1)]
async fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let distribution = matches!(args.as_slice(), [mode] if mode == "--distribution-control");
    let result = match args.as_slice() {
        [] => run(false).await,
        [mode] if mode == "--distribution-control" => run(true).await,
        [mode] if mode == "--worker" => worker::run().await,
        _ => Err("usage: kxed-task-orchestrator [--distribution-control]".into()),
    };
    if let Err(error) = result {
        let label = if distribution {
            "TASK_DISTRIBUTION"
        } else {
            "DURABLE_TASKS"
        };
        eprintln!("{label} FAIL: {error}");
        std::process::exit(1);
    }
}

async fn run(distribution: bool) -> Result<(), String> {
    let url = std::env::var("KXED_TASK_BENCH_DATABASE_URL").map_err(|_| {
        "KXED_TASK_BENCH_DATABASE_URL must select a dedicated PostgreSQL, MySQL, Redis or Valkey datasource"
    })?;
    let checksum = workload::expected_checksum(workload::PARTITIONS);
    let warmup_checksum = workload::expected_checksum(worker::WARMUP);
    let poll_interval_millis = worker::poll_interval_millis()?;
    let counts: &[usize] = if distribution {
        &[10]
    } else {
        &[1, 2, 4, 8, 10]
    };
    let repetitions = if distribution { 20 } else { 3 };
    println!(
        "TASK_CONFIG {}",
        kxed::serde_json::json!({
            "partition_count": workload::PARTITIONS,
            "cpu_rounds_per_partition": workload::CPU_ROUNDS,
            "tokio_threads_per_app": 1,
            "task_concurrency_per_app": 8,
            "normal_in_flight": 128,
            "map_reduce_roots": 16,
            "children_per_root": 32,
            "per_root_in_flight": 8,
            "storage_poll_interval_ms": poll_interval_millis,
            "nodes": counts,
            "repetitions": repetitions,
            "distribution_control": distribution,
            "single_scheduler_index": distribution.then_some(1),
            "backend": fixture::backend(&url),
            "hardware_scope": "same host; N App runtime threads; database and controller excluded from process resources",
        })
    );
    let mut baseline = None;
    let mut failures = Vec::new();
    for &count in counts {
        let case = Case {
            nodes: count,
            repetitions,
            scheduler: distribution.then_some(1),
        };
        let summary = run_case(&url, case, checksum, warmup_checksum, baseline.as_ref()).await?;
        if let Some(reference) = &baseline {
            for (mode, actual, base) in [
                ("normal", summary.normal, reference.normal),
                ("map_reduce", summary.map_reduce, reference.map_reduce),
            ] {
                if actual <= base {
                    failures.push(format!(
                        "N={count} {mode} median throughput did not exceed N=1: {:.3}x",
                        actual / base
                    ));
                }
            }
        } else {
            baseline = Some(summary);
        }
    }
    if !failures.is_empty() {
        return Err(failures.join("; "));
    }
    println!(
        "{} PASS",
        if distribution {
            "TASK_DISTRIBUTION"
        } else {
            "DURABLE_TASKS"
        }
    );
    Ok(())
}

async fn run_case(
    url: &str,
    case: Case,
    checksum: u64,
    warmup_checksum: u64,
    baseline: Option<&Summary>,
) -> Result<Summary, String> {
    let count = case.nodes;
    let fixture = Fixture::new(url).await?;
    let mut nodes = Vec::with_capacity(count);
    let result = exercise(
        url,
        &fixture,
        &mut nodes,
        case,
        checksum,
        warmup_checksum,
        baseline,
    )
    .await;
    let mut failures = Vec::new();
    if let Err(error) = &result {
        failures.push(error.clone());
    }
    for stopped in futures_util::future::join_all(nodes.iter_mut().map(Node::stop)).await {
        if let Err(error) = stopped {
            failures.push(error);
        }
    }
    if nodes.iter().all(Node::reaped) {
        match fixture.cleanup().await {
            Ok(rows) => println!(
                "TASK_CLEANUP n={count} namespace={} deleted_records_or_keys={rows} remaining_records_or_keys=0",
                fixture.namespace
            ),
            Err(error) => failures.push(format!("{error}; namespace={}", fixture.namespace)),
        }
    } else {
        failures.push(format!(
            "workers remain alive; namespace retained: {}",
            fixture.namespace
        ));
    }
    if failures.is_empty() {
        result
    } else {
        Err(failures.join("; "))
    }
}

async fn exercise(
    url: &str,
    fixture: &Fixture,
    nodes: &mut Vec<Node>,
    case: Case,
    checksum: u64,
    warmup_checksum: u64,
    baseline: Option<&Summary>,
) -> Result<Summary, String> {
    let count = case.nodes;
    let reservations = (0..count)
        .map(|_| UdpSocket::bind("127.0.0.1:0"))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    let addresses = reservations
        .iter()
        .map(|socket| socket.local_addr().map(|address| address.to_string()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    for (index, reservation) in reservations.into_iter().enumerate() {
        let seed = if count == 1 {
            ""
        } else {
            &addresses[(index + 1) % count]
        };
        drop(reservation);
        nodes.push(Node::spawn(
            url,
            &fixture.namespace,
            count,
            &addresses[index],
            seed,
            case.scheduler.is_none_or(|scheduler| scheduler == index),
        )?);
    }
    for (node, expected) in nodes.iter_mut().zip(&addresses) {
        if &node.ready().await? != expected {
            return Err("worker announced a different gossip address".into());
        }
    }
    wait_cluster(nodes, count).await?;
    let pids: BTreeSet<_> = nodes.iter().map(|node| node.pid).collect();
    let required = if count == 1 {
        pids.clone()
    } else {
        nodes.iter().skip(1).map(|node| node.pid).collect()
    };
    println!(
        "TASK_CLUSTER {}",
        kxed::serde_json::json!({
            "n": count, "submitter_pid": nodes[0].pid, "pids": pids,
            "scheduler_pids": nodes.iter().enumerate()
                .filter(|(index, _)| case.scheduler.is_none_or(|scheduler| scheduler == *index))
                .map(|(_, node)| node.pid).collect::<Vec<_>>(),
        })
    );
    let idle_before = samples(nodes).await?;
    let idle_started = std::time::Instant::now();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let idle_after = samples(nodes).await?;
    let idle_elapsed = idle_started.elapsed().as_secs_f64();
    let idle_cpu_micros: u64 = idle_after
        .iter()
        .zip(&idle_before)
        .map(|(after, before)| after.process.cpu_micros - before.process.cpu_micros)
        .sum();
    println!(
        "TASK_IDLE {}",
        kxed::serde_json::json!({
            "n": count, "peer_sessions_per_app": count - 1, "elapsed_seconds": idle_elapsed,
            "cpu_percent": idle_cpu_micros as f64 / 10_000.0 / idle_elapsed,
            "peak_rss_bytes": idle_after.iter().map(|sample| sample.process.peak_rss_bytes).sum::<u64>(),
        })
    );
    let warmup = nodes[0].measure("warmup").await?;
    report::verify(
        &warmup,
        worker::WARMUP,
        warmup_checksum,
        &pids,
        &BTreeSet::new(),
        &BTreeSet::new(),
    )?;
    let mut normal = Vec::new();
    let mut graph = Vec::new();
    for repetition in 1..=case.repetitions {
        for mode in ["normal", "map_reduce"] {
            let before = samples(nodes).await?;
            let measurement = nodes[0].measure(mode).await?;
            let after = samples(nodes).await?;
            let expected_roots = if mode == "map_reduce" {
                workload::ROOTS
            } else {
                0
            };
            let proof = report::completed_coordinators(&before, &after, expected_roots).and_then(
                |coordinators| {
                    report::verify(
                        &measurement,
                        workload::PARTITIONS,
                        checksum,
                        &pids,
                        &required,
                        &coordinators,
                    )
                },
            );
            if let Err(error) = proof {
                eprintln!(
                    "TASK_DISTRIBUTION_SAMPLE {}",
                    kxed::serde_json::json!({
                        "n": count, "repetition": repetition, "mode": mode,
                        "measurement": measurement, "before": before, "after": after,
                    })
                );
                return Err(error);
            }
            let rate = report::print(count, repetition, mode, &measurement, &before, &after)?;
            if mode == "normal" {
                normal.push(rate);
            } else {
                graph.push(rate);
            }
        }
    }
    Ok(report::summarize(count, &mut normal, &mut graph, baseline))
}

async fn samples(nodes: &mut [Node]) -> Result<Vec<resources::Sample>, String> {
    futures_util::future::try_join_all(nodes.iter_mut().map(Node::sample)).await
}

async fn wait_cluster(nodes: &mut [Node], expected: usize) -> Result<(), String> {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let mut converged = true;
            for node in nodes.iter_mut() {
                converged &= node.converged(expected).await?;
            }
            if converged {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| "Task benchmark Fabric did not converge within 30s".to_string())?
}
