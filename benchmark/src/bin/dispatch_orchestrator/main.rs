mod breakdown;
mod faults;
mod measurement;
mod process;
mod protocol;
mod worker;
mod workload;

use kxed_bench::launch::{ports, Launcher};
use process::Node;
use protocol::{Command, Mode, Reply};
use std::time::Duration;

/// 1 vCPU 下轻量调用每秒约百万次，8192 次的窗口只有 10ms 上下，墙钟抖动盖过 5% 级的变化；20 万次使窗口不低于 0.2 秒。
const LIGHT_CALLS: u64 = 200_000;

fn main() {
    kxed_bench::require_release_build();
    let args: Vec<_> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [mode, threads] if mode == "--worker" => parse_threads(threads)
            .and_then(|threads| {
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(threads)
                    .enable_all()
                    .build()
                    .map_err(|error| error.to_string())
            })
            .and_then(|runtime| runtime.block_on(worker::run())),
        _ => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| error.to_string())
            .and_then(|runtime| runtime.block_on(run(&args))),
    };
    if let Err(error) = result {
        eprintln!("DISPATCH FAIL: {error}");
        std::process::exit(1);
    }
}

async fn run(args: &[String]) -> Result<(), String> {
    if let [flag] = args {
        if flag == "--local-breakdown" {
            let light: Vec<_> = (0..LIGHT_CALLS).collect();
            return breakdown::run(&Launcher::from_env()?, &light).await;
        }
        if flag == "--faults" {
            return faults::run(&Launcher::from_env()?).await;
        }
    }
    let cases = match args {
        [] => vec![
            (1, 1),
            (2, 1),
            (4, 1),
            (8, 1),
            (10, 1),
            (1, 2),
            (1, 4),
            (2, 2),
            (2, 4),
        ],
        [flag, nodes, thread_flag, threads] if flag == "--nodes" && thread_flag == "--threads" => {
            let nodes = nodes.parse::<usize>().map_err(|_| "invalid node count")?;
            if ![1, 2, 4, 8, 10].contains(&nodes) {
                return Err("nodes must be 1, 2, 4, 8 or 10".into());
            }
            vec![(nodes, parse_threads(threads)?)]
        }
        _ => {
            return Err(
                "usage: kxed-dispatch-orchestrator [--nodes N --threads 1|2|4 | --local-breakdown | --faults]"
                    .into(),
            )
        }
    };
    let expected: Vec<_> = (0..512).map(kxed_bench::cpu::expected).collect();
    let light: Vec<_> = (0..LIGHT_CALLS).collect();
    let launcher = Launcher::from_env()?;
    let topology = format!("real App processes, same binary; {}", launcher.topology());
    let largest = cases.iter().map(|(count, _)| *count).max().unwrap_or(1);
    println!(
        "DISPATCH_CONFIG {}",
        kxed::serde_json::json!({
            "cases": cases, "cpu_rounds_per_call": kxed_bench::cpu::ROUNDS, "compute_calls": expected.len(),
            "light_calls": light.len(), "repetitions": 3, "window": 64,
            "source": "highest node id; Tokio control distributes fixed work evenly across Apps",
            "timing": "controller round trip including reply IPC; worker compute interval also reported",
            "resources": "App CPU deltas and lifetime peak RSS; controller excluded; no busy retries",
            "topology": topology,
            "launcher": launcher.kind(), "launcher_settings": launcher.settings(),
            "instances": launcher.instances(largest)?,
        })
    );
    for (count, threads) in cases {
        run_case(&launcher, count, threads, &expected, &light).await?;
    }
    println!("DISPATCH PASS");
    Ok(())
}

async fn run_case(
    launcher: &Launcher,
    count: usize,
    threads: usize,
    expected: &[u64],
    light: &[u64],
) -> Result<(), String> {
    let reservations = (0..count)
        .map(|index| launcher.reserve_udp(index, ports::GOSSIP))
        .collect::<Result<Vec<_>, _>>()?;
    let addresses: Vec<_> = reservations
        .iter()
        .map(|reservation| reservation.address.to_string())
        .collect();
    let namespace = format!("dispatch-bench-{}", uuid::Uuid::new_v4().simple());
    let mut nodes = Vec::with_capacity(count);
    let result = async {
        for (index, reservation) in reservations.into_iter().enumerate() {
            drop(reservation);
            nodes.push(Node::spawn(launcher, &namespace, &addresses, index, threads, &[])?);
        }
        for node in &mut nodes { node.ready().await?; }
        converge(&mut nodes).await?;
        let mut modes = vec![Mode::Tokio, Mode::Dispatch];
        if count == 1 { modes.push(Mode::LocalAsk); }
        if count == 2 { modes.push(Mode::PeerAsk); }
        for (compute, values) in [(false, light), (true, expected)] {
            for mode in &modes {
                measurement::run(&mut nodes, threads, *mode, &values[..32], compute, 0).await?;
            }
            let mut rates = vec![Vec::new(); modes.len()];
            for repetition in 1..=3 {
                for offset in 0..modes.len() {
                    let index = (offset + repetition - 1) % modes.len();
                    rates[index].push(measurement::run(&mut nodes, threads, modes[index], values, compute, repetition).await?.per_second);
                }
            }
            for (mode, mut rates) in modes.iter().zip(rates) {
                rates.sort_by(f64::total_cmp);
                println!("DISPATCH_MEDIAN {}", kxed::serde_json::json!({"nodes": count, "threads_per_app": threads, "compute": compute, "mode": mode, "per_second": rates[1]}));
            }
        }
        Ok::<_, String>(())
    }.await;
    let mut errors = result.err().into_iter().collect::<Vec<_>>();
    for stopped in futures_util::future::join_all(nodes.iter_mut().map(Node::stop)).await {
        if let Err(error) = stopped {
            errors.push(error);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

async fn converge(nodes: &mut [Node]) -> Result<(), String> {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let states = futures_util::future::try_join_all(
                nodes.iter_mut().map(|node| node.request(&Command::Cluster)),
            )
            .await?;
            if states
                .iter()
                .all(|state| matches!(state, Reply::Cluster { ready: true }))
            {
                return Ok::<_, String>(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| "dispatch cluster convergence timeout")?
}

fn parse_threads(value: &str) -> Result<usize, String> {
    match value.parse() {
        Ok(threads @ (1 | 2 | 4)) => Ok(threads),
        _ => Err("threads must be 1, 2 or 4".into()),
    }
}
