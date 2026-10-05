mod compute;
mod faults;
mod measurement;
mod observation;
mod process;
mod worker;

use kxed_bench::launch::{ports, Launcher};
use process::Node;
use std::time::Duration;

#[tokio::main(flavor = "multi_thread", worker_threads = 1)]
async fn main() {
    kxed_bench::require_release_build();
    let args: Vec<_> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [] => run(&[1, 2, 4, 8, 10]).await,
        [mode] if mode == "--worker" => worker::run().await,
        [flag, count] if flag == "--nodes" => match count.parse::<usize>() {
            Ok(count @ (1 | 2 | 4 | 8 | 10)) => run(&[count]).await,
            _ => Err("--nodes must be 1, 2, 4, 8 or 10".into()),
        },
        _ => Err("usage: kxed-event-orchestrator [--nodes N]".into()),
    };
    if let Err(error) = result {
        eprintln!("EVENTS FAIL: {error}");
        std::process::exit(1);
    }
}

async fn run(counts: &[usize]) -> Result<(), String> {
    let launcher = Launcher::from_env()?;
    let clock = format!("{}; callbacks include payload validation", launcher.clock());
    println!(
        "EVENT_CONFIG {}",
        kxed::serde_json::json!({
            "nodes": counts, "tokio_threads_per_app": 1, "listeners_per_process": 2, "repetitions": 3,
        "events_per_round": {"64_bytes": measurement::EVENTS, "1024_bytes": measurement::EVENTS, "16384_bytes": measurement::LARGE_EVENTS},
            "single_publisher_window": 32, "all_publishers_window_each": 16,
            "compute_events_per_round": compute::EVENTS, "cpu_rounds_per_callback": kxed_bench::cpu::ROUNDS,
            "delivery": "best-effort; no retries; sequence and complete payload verified per listener",
            "timing": "end-to-end bounded publication windows, including controller IPC and waiting for all listeners",
            "resources": "sum of App processes including listener ledgers; controller excluded; RSS is lifetime peak",
            "clock": clock,
            "launcher": launcher.kind(), "launcher_settings": launcher.settings(),
            "instances": launcher.instances(counts.iter().copied().max().unwrap_or(1))?,
        })
    );
    for count in counts {
        run_case(&launcher, *count).await?;
    }
    println!("EVENTS PASS nodes={counts:?}");
    Ok(())
}

async fn run_case(launcher: &Launcher, count: usize) -> Result<(), String> {
    let namespace = format!("event-bench-{}", uuid::Uuid::new_v4().simple());
    let reservations = (0..count)
        .map(|index| launcher.reserve_udp(index, ports::GOSSIP))
        .collect::<Result<Vec<_>, _>>()?;
    let addresses: Vec<_> = reservations
        .iter()
        .map(|reservation| reservation.address.to_string())
        .collect();
    let mut nodes = Vec::with_capacity(count);
    let result = async {
        for (index, reservation) in reservations.into_iter().enumerate() {
            let seed = if count == 1 { "" } else { &addresses[(index + 1) % count] };
            drop(reservation);
            nodes.push(Node::spawn(launcher, index, &namespace, count, &addresses[index], seed)?);
        }
        for (node, address) in nodes.iter_mut().zip(&addresses) {
            node.ready(address).await?;
        }
        converge(&mut nodes).await?;
        println!("EVENT_CLUSTER {}", kxed::serde_json::json!({ "n": count, "pids": nodes.iter().map(|node| node.pid).collect::<Vec<_>>() }));
        exercise(launcher, &mut nodes, &namespace, &addresses).await
    }.await;
    let mut failures = result.err().into_iter().collect::<Vec<_>>();
    for result in futures_util::future::join_all(nodes.iter_mut().map(Node::stop)).await {
        if let Err(error) = result {
            failures.push(error);
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

async fn exercise(
    launcher: &Launcher,
    nodes: &mut Vec<Node>,
    namespace: &str,
    addresses: &[String],
) -> Result<(), String> {
    faults::deliver(nodes, 1, 128).await?;
    let payloads = payload_filter()?;
    let mut run = 10;
    for (payload_bytes, all_publishers) in [(64, false), (1024, false), (16_384, false), (64, true)]
    {
        if payloads
            .as_ref()
            .is_some_and(|payloads| !payloads.contains(&payload_bytes))
        {
            continue;
        }
        let mut rates = Vec::with_capacity(3);
        for repetition in 1..=3 {
            rates.push(
                measurement::healthy(nodes, run, payload_bytes, all_publishers, repetition, None)
                    .await?,
            );
            run += 1;
        }
        rates.sort_by(f64::total_cmp);
        println!(
            "EVENT_MEDIAN {}",
            kxed::serde_json::json!({
                "n": nodes.len(), "publishers": if all_publishers { nodes.len() } else { 1 }, "payload_bytes": payload_bytes,
                "mode": if all_publishers { "all_publishers" } else { "single_publisher" }, "callbacks_per_second": rates[1],
            })
        );
    }
    if payloads.is_some() {
        println!("EVENT_FILTERED compute and fault phases skipped by KXED_EVENT_BENCH_PAYLOADS");
        return faults::drain(nodes, 120).await;
    }
    let expected: Vec<_> = (0..u64::from(compute::EVENTS))
        .map(kxed_bench::cpu::expected)
        .collect();
    measurement::healthy(nodes, run, 0, false, 0, Some(&expected[..32])).await?;
    run += 1;
    let mut rates = Vec::with_capacity(3);
    for repetition in 1..=3 {
        rates.push(measurement::healthy(nodes, run, 0, false, repetition, Some(&expected)).await?);
        run += 1;
    }
    rates.sort_by(f64::total_cmp);
    println!(
        "EVENT_COMPUTE_MEDIAN {}",
        kxed::serde_json::json!({
            "n": nodes.len(), "events": compute::EVENTS, "computations": compute::EVENTS as usize * 2 * nodes.len(),
            "cpu_rounds_per_callback": kxed_bench::cpu::ROUNDS, "computations_per_second": rates[1],
        })
    );
    faults::overload(nodes, 100, 64).await?;
    faults::overload(nodes, 101, 16_384).await?;
    faults::panic_isolation(nodes).await?;
    if nodes.len() == 2 {
        faults::restart(launcher, nodes, namespace, addresses, 110).await?;
    }
    faults::drain(nodes, 120).await
}

/// 配对对照只需要矩阵里的个别载荷：`KXED_EVENT_BENCH_PAYLOADS=16384` 只跑这些 payload 的健康轮次。
fn payload_filter() -> Result<Option<Vec<usize>>, String> {
    let Ok(value) = std::env::var("KXED_EVENT_BENCH_PAYLOADS") else {
        return Ok(None);
    };
    value
        .split(',')
        .map(|payload| match payload.trim().parse::<usize>() {
            Ok(bytes @ (64 | 1024 | 16_384)) => Ok(bytes),
            _ => Err("KXED_EVENT_BENCH_PAYLOADS lists 64, 1024 or 16384".to_string()),
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

pub async fn converge(nodes: &mut [Node]) -> Result<(), String> {
    let count = nodes.len();
    let pids: Vec<_> = nodes.iter().map(|node| node.pid).collect();
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            futures_util::future::try_join_all(
                nodes
                    .iter_mut()
                    .map(|node| node.publish(&worker::Command::Probe)),
            )
            .await?;
            let statuses = futures_util::future::try_join_all(
                nodes.iter_mut().map(|node| node.converged(&pids)),
            )
            .await?;
            if statuses.into_iter().all(|ready| ready) {
                return Ok::<_, String>(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| format!("Event cluster did not converge to {count} processes within 30s"))?
}
