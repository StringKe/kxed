mod datasource;
mod exercise;
mod fixture;
mod partition;
mod process;
mod report;
mod resources;
mod scale;
mod sustained;
mod worker;
mod workload;

use exercise::Case;
use fixture::Fixture;
use kxed_bench::baseline::{Report, finish};
use kxed_bench::launch::Launcher;
use kxed_bench::selection;
use process::Node;
use scale::Summary;
use sustained::check::Expected;

#[tokio::main(flavor = "multi_thread", worker_threads = 1)]
async fn main() {
    kxed_bench::require_release_build();
    let args: Vec<_> = std::env::args().skip(1).collect();
    let label = match args.first().map(String::as_str) {
        Some("--distribution-control") => "TASK_DISTRIBUTION",
        Some("--partition") => "TASK_PARTITION",
        Some("--datasource-partition") => datasource::LABEL,
        _ => "DURABLE_TASKS",
    };
    let result = match args.as_slice() {
        [] => Box::pin(run(false)).await,
        [mode] if mode == "--distribution-control" => Box::pin(run(true)).await,
        [mode] if mode == "--partition" => Box::pin(run_partition()).await,
        [mode] if mode == "--datasource-partition" => Box::pin(run_datasource_partition()).await,
        [mode] if mode == "--worker" => Box::pin(worker::run()).await,
        _ => Err("usage: kxed-task-orchestrator [--distribution-control | --partition | --datasource-partition]".into()),
    };
    if let Err(error) = result {
        eprintln!("{label} FAIL: {error}");
        std::process::exit(1);
    }
}

async fn run(distribution: bool) -> Result<(), String> {
    let url = database_url()?;
    let checksum = workload::expected_checksum(workload::PARTITIONS);
    let warmup_checksum = workload::expected_checksum(worker::WARMUP);
    let launcher = Launcher::from_env()?;
    let poll_interval_millis = worker::poll_interval_millis()?;
    let sustained_ms = sustained::window_ms()?;
    let selected_nodes = selection::TASK.nodes()?.filter(|_| !distribution);
    let selected_repetitions = selection::TASK.repetitions()?.filter(|_| !distribution);
    let counts: &[usize] = match (&selected_nodes, distribution) {
        (_, true) => &[10],
        (Some(nodes), false) => nodes,
        (None, false) => &selection::DEFAULT_NODES,
    };
    let repetitions = match (selected_repetitions, distribution) {
        (_, true) => 20,
        (Some(repetitions), false) => repetitions,
        (None, false) => selection::DEFAULT_REPETITIONS,
    };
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
    let mut metrics = Vec::new();
    let mut expected = Expected::default();
    for &count in counts {
        let case = Case {
            nodes: count,
            repetitions,
            scheduler: distribution.then_some(1),
            checksum,
            warmup_checksum,
            sustained_ms,
            ledger: false,
        };
        let summary = Box::pin(run_case(
            &launcher,
            &url,
            case,
            baseline.as_ref(),
            &mut expected,
        ))
        .await?;
        metrics.extend(summary.metrics(count));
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
    // 非默认轮询间隔与分布控制组改变了测量含义，记录到 scope 里，与默认基线比较时直接报错。
    let mut report = Report::new("kxed-task-orchestrator", launcher.host_profile(), metrics)
        .scope("backend", fixture::backend(&url))
        .scope("poll_interval_ms", poll_interval_millis)
        .scope("distribution_control", distribution);
    if selected_nodes.is_some() || selected_repetitions.is_some() {
        report = report
            .scope("nodes", format!("{counts:?}"))
            .scope("repetitions", repetitions);
    }
    match finish(&report) {
        Ok(regressions) => failures.extend(regressions),
        Err(error) => failures.push(format!("baseline: {error}")),
    }
    if !failures.is_empty() {
        return Err(failures.join("; "));
    }
    if !distribution && counts.len() == 1 {
        println!("D3 UNKNOWN single N");
        println!("DURABLE_TASKS UNKNOWN single N={}", counts[0]);
        return Ok(());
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

async fn run_partition() -> Result<(), String> {
    let url = database_url()?;
    let launcher = Launcher::from_env()?;
    if let Some(reason) = partition::unsupported(&launcher) {
        println!("TASK_PARTITION=SKIP reason={reason:?}");
        return Ok(());
    }
    let case = Case {
        nodes: partition::NODES,
        repetitions: 1,
        scheduler: None,
        checksum: workload::expected_checksum(workload::PARTITIONS),
        warmup_checksum: workload::expected_checksum(worker::WARMUP),
        sustained_ms: sustained::window_ms()?,
        ledger: false,
    };
    let fixture = Fixture::new(&url).await?;
    let mut nodes = Vec::with_capacity(case.nodes);
    let result = partition::run(&launcher, &url, &fixture, &mut nodes, case).await;
    settle(&fixture, &mut nodes, case.nodes, result).await?;
    println!("TASK_PARTITION PASS");
    Ok(())
}

async fn run_datasource_partition() -> Result<(), String> {
    let url = database_url()?;
    let launcher = Launcher::from_env()?;
    if let Some(reason) = datasource::unsupported(&launcher) {
        println!("{}=SKIP reason={reason:?}", datasource::LABEL);
        return Ok(());
    }
    let endpoint = datasource::endpoint(&url)?;
    let case = Case {
        nodes: datasource::NODES,
        repetitions: 1,
        scheduler: None,
        checksum: workload::expected_checksum(workload::PARTITIONS),
        warmup_checksum: workload::expected_checksum(worker::WARMUP),
        sustained_ms: sustained::window_ms()?,
        ledger: true,
    };
    let fixture = Fixture::new(&url).await?;
    let ledger = datasource::ledger::Store::prepare(&url, &fixture.namespace).await?;
    let mut nodes = Vec::with_capacity(case.nodes);
    let scenario = datasource::Scenario {
        launcher: &launcher,
        url: &url,
        endpoint,
        fixture: &fixture,
        ledger: &ledger,
    };
    let result = scenario.run(&mut nodes, case).await;
    let result = settle(&fixture, &mut nodes, case.nodes, result).await;
    let cleaned = ledger.cleanup().await;
    result?;
    cleaned?;
    println!("{} PASS", datasource::LABEL);
    Ok(())
}

fn database_url() -> Result<String, String> {
    std::env::var("KXED_BENCH_TASK_DATABASE_URL").map_err(|_| {
        "KXED_BENCH_TASK_DATABASE_URL must select a dedicated PostgreSQL, MySQL, Redis or Valkey datasource".to_string()
    })
}

async fn run_case(
    launcher: &Launcher,
    url: &str,
    case: Case,
    baseline: Option<&Summary>,
    expected: &mut Expected,
) -> Result<Summary, String> {
    let fixture = Fixture::new(url).await?;
    let mut nodes = Vec::with_capacity(case.nodes);
    let result = exercise::run(
        launcher, url, &fixture, &mut nodes, case, baseline, expected,
    )
    .await;
    settle(&fixture, &mut nodes, case.nodes, result).await
}

/// 无论测量成败都停掉 worker 并清理 namespace；worker 未退出时保留 namespace 供排查。
async fn settle<T>(
    fixture: &Fixture,
    nodes: &mut [Node],
    count: usize,
    result: Result<T, String>,
) -> Result<T, String> {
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
