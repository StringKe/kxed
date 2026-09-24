mod exercise;
mod fixture;
mod process;
mod report;
mod resources;
mod scale;
mod sustained;
mod worker;
mod workload;

use exercise::Case;
use fixture::Fixture;
use kxed_bench::launch::Launcher;
use process::Node;
use scale::Summary;
use sustained::check::Expected;

#[tokio::main(flavor = "multi_thread", worker_threads = 1)]
async fn main() {
    kxed_bench::require_release_build();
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
    let launcher = Launcher::from_env()?;
    let poll_interval_millis = worker::poll_interval_millis()?;
    let sustained_ms = sustained::window_ms()?;
    let counts: &[usize] = if distribution {
        &[10]
    } else {
        &[1, 2, 4, 8, 10]
    };
    let repetitions = if distribution { 20 } else { 3 };
    let scope = format!(
        "{}; database and controller run outside the App instances and are excluded from process resources",
        launcher.topology()
    );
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
            "map_emit": worker::emit_mode()?,
            "nodes": counts,
            "repetitions": repetitions,
            "distribution_control": distribution,
            "single_scheduler_index": distribution.then_some(1),
            "backend": fixture::backend(&url),
            "sustained_modes": sustained::MODES,
            "sustained_warmup_ms": sustained::WARMUP_MS,
            "sustained_window_ms": sustained_ms,
            "sustained_rule": "in-flight window kept full; Normal counts verified results observed inside the window, MapReduce counts children each process completed between the window samples; every submitted task drained and verified before the next mode",
            "launcher": launcher.kind(),
            "launcher_settings": launcher.settings(),
            "instances": launcher.instances(counts.iter().copied().max().unwrap_or(1))?,
            "hardware_scope": scope,
        })
    );
    let mut baseline = None;
    let mut failures = Vec::new();
    let mut expected = Expected::default();
    for &count in counts {
        let case = Case {
            nodes: count,
            repetitions,
            scheduler: distribution.then_some(1),
            checksum,
            warmup_checksum,
            sustained_ms,
        };
        let summary = run_case(&launcher, &url, case, baseline.as_ref(), &mut expected).await?;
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
    launcher: &Launcher,
    url: &str,
    case: Case,
    baseline: Option<&Summary>,
    expected: &mut Expected,
) -> Result<Summary, String> {
    let count = case.nodes;
    let fixture = Fixture::new(url).await?;
    let mut nodes = Vec::with_capacity(count);
    let result = exercise::run(
        launcher, url, &fixture, &mut nodes, case, baseline, expected,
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
