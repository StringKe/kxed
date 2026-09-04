//! Resident 多进程门禁：三个真实 `kxed-resident-node` 进程，验证同一实体在稳态、
//! owner 冻结（SIGSTOP/SIGCONT）与 owner crash（SIGKILL）下始终只有一个执行者，
//! 且计数与 fence 在全部成功调用上连续：双 owner 或陈旧实例复用都会被账本判失败。

#[path = "resident_orchestrator/http.rs"]
mod http;
#[path = "resident_orchestrator/ledger.rs"]
mod ledger;
#[path = "resident_orchestrator/phases.rs"]
mod phases;
#[path = "resident_orchestrator/process.rs"]
mod process;

use ledger::Ledger;
use process::{signal, spawn, wait_clean_exit, Node, Ports, Settings};
use std::time::{Duration, Instant};

const NODES: usize = 3;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let temp = match process::TempWorkspace::new() {
        Ok(temp) => temp,
        Err(error) => {
            eprintln!("FAIL {error}");
            std::process::exit(1);
        }
    };
    match run(&temp).await {
        Ok(()) => println!("RESIDENT PASS"),
        Err(error) => {
            // 失败时保留工作目录：node-*.log 是唯一的进程侧证据。
            eprintln!("FAIL {error}");
            eprintln!("logs kept at {}", temp.path().display());
            std::mem::forget(temp);
            std::process::exit(1);
        }
    }
}

async fn wait_converged(nodes: &[Node], live: usize, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    for node in nodes {
        loop {
            if http::ready(node.http).await {
                if let Some(text) = http::metrics(node.http).await {
                    let live_ok =
                        http::metric(&text, "kxed_fabric_live_nodes") == Some(live as f64);
                    let placement_ok = http::metric(&text, "kxed_placement_degraded") == Some(0.0);
                    if live_ok && placement_ok {
                        break;
                    }
                }
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "node {} did not converge to {live} live nodes with a non-degraded placement view",
                    node.index
                ));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    Ok(())
}

async fn run(temp: &process::TempWorkspace) -> Result<(), String> {
    let bin = process::node_bin()?;
    let cluster_id = format!(
        "kxed-resident-{}-{}",
        std::process::id(),
        kxed_bench::epoch_ms()
    );
    let settings = Settings {
        bin: &bin,
        store: temp.path(),
        cluster_id: &cluster_id,
        quorum: NODES / 2 + 1,
    };
    let ports: Vec<Ports> = (0..NODES)
        .map(|_| Ports::reserve())
        .collect::<Result<_, _>>()?;
    let gossip: Vec<String> = ports.iter().map(|port| port.gossip.to_string()).collect();
    let started = Instant::now();
    let mut nodes = Vec::with_capacity(NODES);
    for (index, port) in ports.iter().enumerate() {
        let seeds: Vec<&str> = gossip
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .map(|(_, seed)| seed.as_str())
            .collect();
        nodes.push(spawn(&settings, index, port, &seeds.join(","))?);
    }
    wait_converged(&nodes, NODES, Duration::from_secs(15)).await?;
    println!("R0 converge={}ms", started.elapsed().as_millis());

    let mut ledger = Ledger::new();
    let owner = phases::steady_state(&nodes, &mut ledger).await?;
    let survivor = phases::freeze_and_resume(&mut nodes, &mut ledger, owner).await?;
    phases::crash(&mut nodes, &mut ledger, survivor).await?;

    for node in &nodes {
        if let Some(pid) = node.pid() {
            signal(pid, "-TERM").await?;
        }
    }
    wait_clean_exit(&mut nodes, Duration::from_secs(20)).await?;
    println!(
        "R5 clean_exit=true calls={} fence={}",
        ledger.calls(),
        ledger.fence()
    );
    Ok(())
}
