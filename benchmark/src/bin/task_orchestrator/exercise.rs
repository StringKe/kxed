use super::fixture::Fixture;
use super::process::{Node, Spec};
use super::scale::{Rates, Summary};
use super::sustained::{self, check::Expected, Window};
use super::{report, resources, worker, workload};
use kxed_bench::launch::{ports, Launcher};
use std::collections::BTreeSet;
use std::time::Duration;

#[derive(Clone, Copy)]
pub struct Case {
    pub nodes: usize,
    pub repetitions: usize,
    pub scheduler: Option<usize>,
    pub checksum: u64,
    pub warmup_checksum: u64,
    pub sustained_ms: u64,
    /// 数据源分区场景：缩短租期并给 handler 接上外部账本。
    pub ledger: bool,
}

struct Proof<'a> {
    pids: &'a BTreeSet<u32>,
    required: &'a BTreeSet<u32>,
}

pub async fn run(
    launcher: &Launcher,
    url: &str,
    fixture: &Fixture,
    nodes: &mut Vec<Node>,
    case: Case,
    baseline: Option<&Summary>,
    expected: &mut Expected,
) -> Result<Summary, String> {
    let count = case.nodes;
    let pids = launch(launcher, url, fixture, nodes, case).await?;
    let required = if count == 1 {
        pids.clone()
    } else {
        nodes.iter().skip(1).map(|node| node.pid).collect()
    };
    measure_case(nodes, case, &pids, &required, baseline, expected).await
}

/// 拉起 `case.nodes` 个 worker、等 Fabric 汇合并打印集群身份，返回全部 worker 的 pid。
pub async fn launch(
    launcher: &Launcher,
    url: &str,
    fixture: &Fixture,
    nodes: &mut Vec<Node>,
    case: Case,
) -> Result<BTreeSet<u32>, String> {
    let count = case.nodes;
    let reservations = (0..count)
        .map(|index| launcher.reserve_udp(index, ports::GOSSIP))
        .collect::<Result<Vec<_>, _>>()?;
    let addresses: Vec<_> = reservations
        .iter()
        .map(|reservation| reservation.address.to_string())
        .collect();
    for (index, reservation) in reservations.into_iter().enumerate() {
        let seed = if count == 1 {
            ""
        } else {
            &addresses[(index + 1) % count]
        };
        drop(reservation);
        let spec = Spec {
            url,
            namespace: &fixture.namespace,
            nodes: count,
            gossip: &addresses[index],
            seed,
            scheduling_enabled: case.scheduler.is_none_or(|scheduler| scheduler == index),
            ledger: case.ledger,
            connect_timeout_ms: case
                .ledger
                .then(|| super::datasource::connect_timeout_ms(url, index))
                .flatten(),
        };
        nodes.push(Node::spawn(launcher, index, &spec)?);
    }
    for (node, expected) in nodes.iter_mut().zip(&addresses) {
        if &node.ready().await? != expected {
            return Err("worker announced a different gossip address".into());
        }
    }
    wait_cluster(nodes, count).await?;
    let pids: BTreeSet<_> = nodes.iter().map(|node| node.pid).collect();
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
        case.warmup_checksum,
        &pids,
        &BTreeSet::new(),
        &BTreeSet::new(),
    )?;
    Ok(pids)
}

async fn measure_case(
    nodes: &mut [Node],
    case: Case,
    pids: &BTreeSet<u32>,
    required: &BTreeSet<u32>,
    baseline: Option<&Summary>,
    expected: &mut Expected,
) -> Result<Summary, String> {
    let count = case.nodes;
    let proof = Proof { pids, required };
    let mut rates = Rates::default();
    for repetition in 1..=case.repetitions {
        for mode in ["normal", "map_reduce"] {
            let rate = fixed(nodes, repetition, mode, case, &proof).await?;
            rates.push(mode, rate);
        }
        for mode in sustained::MODES {
            let rate = steady(nodes, repetition, mode, case, &proof, expected).await?;
            rates.push(mode, rate);
        }
    }
    Ok(super::scale::summarize(count, &mut rates, baseline))
}

async fn fixed(
    nodes: &mut [Node],
    repetition: usize,
    mode: &str,
    case: Case,
    proof: &Proof<'_>,
) -> Result<f64, String> {
    let count = case.nodes;
    let before = samples(nodes).await?;
    let measurement = nodes[0].measure(mode).await?;
    let after = samples(nodes).await?;
    let expected_roots = if mode == "map_reduce" {
        workload::ROOTS
    } else {
        0
    };
    let verified =
        report::completed_coordinators(&before, &after, expected_roots).and_then(|coordinators| {
            report::verify(
                &measurement,
                workload::PARTITIONS,
                case.checksum,
                proof.pids,
                proof.required,
                &coordinators,
            )
        });
    if let Err(error) = verified {
        eprintln!(
            "TASK_DISTRIBUTION_SAMPLE {}",
            kxed::serde_json::json!({
                "n": count, "repetition": repetition, "mode": mode,
                "measurement": measurement, "before": before, "after": after,
            })
        );
        return Err(error);
    }
    report::print(count, repetition, mode, &measurement, &before, &after)
}

/// 稳态模式先用稳定采样确认空闲，再下发墙钟窗口；排空后的稳定采样证明执行 gauge 归零。
async fn steady(
    nodes: &mut [Node],
    repetition: usize,
    mode: &str,
    case: Case,
    proof: &Proof<'_>,
    expected: &mut Expected,
) -> Result<f64, String> {
    let before = samples(nodes).await?;
    let window = Window::schedule(case.sustained_ms);
    for node in nodes.iter_mut() {
        node.schedule_cpu(&window).await?;
    }
    let measurement = nodes[0].sustain(mode, &window).await?;
    let cpu = futures_util::future::try_join_all(nodes.iter_mut().map(Node::cpu_window)).await?;
    let after = samples(nodes).await?;
    let roots = if mode == "map_reduce_sustained" {
        measurement.submitted
    } else {
        0
    };
    let verified =
        sustained::check::window_partitions(mode, &measurement, &cpu).and_then(|window| {
            let coordinators = report::completed_coordinators(&before, &after, roots)?;
            sustained::check::verify(
                mode,
                &measurement,
                window.values().sum(),
                expected,
                proof.pids,
                proof.required,
                &coordinators,
            )
        });
    if let Err(error) = verified {
        eprintln!(
            "TASK_DISTRIBUTION_SAMPLE {}",
            kxed::serde_json::json!({
                "n": case.nodes, "repetition": repetition, "mode": mode,
                "submitted": measurement.submitted, "drained": measurement.results.len(),
                "before": before, "after": after,
            })
        );
        return Err(error);
    }
    sustained::check::print(
        case.nodes,
        repetition,
        mode,
        &measurement,
        &cpu,
        &before,
        &after,
    )
}

async fn samples(nodes: &mut [Node]) -> Result<Vec<resources::Sample>, String> {
    futures_util::future::try_join_all(nodes.iter_mut().map(Node::sample)).await
}

pub async fn wait_cluster(nodes: &mut [Node], expected: usize) -> Result<(), String> {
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
