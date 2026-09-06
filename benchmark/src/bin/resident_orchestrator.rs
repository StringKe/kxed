//! Resident 多进程门禁：三个真实 `kxed-resident-node` 进程，验证同一实体在稳态、
//! 冻结、quorum 收缩、crash、同 NodeId 重启与优雅交接下始终只有一个执行者。双
//! owner、陈旧实例复用与旧 owner 的迟到写入都会被账本或存储 CAS 判失败。

#[path = "resident_orchestrator/fence_cas.rs"]
mod fence_cas;
#[path = "resident_orchestrator/handover.rs"]
mod handover;
#[path = "resident_orchestrator/http.rs"]
mod http;
#[path = "resident_orchestrator/ledger.rs"]
mod ledger;
#[path = "resident_orchestrator/phases.rs"]
mod phases;
#[path = "resident_orchestrator/probe.rs"]
mod probe;
#[path = "resident_orchestrator/process.rs"]
mod process;
#[path = "resident_orchestrator/quorum.rs"]
mod quorum;
#[path = "resident_orchestrator/restart.rs"]
mod restart;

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
    let mut nodes = launch(&settings).await?;
    let mut ledger = Ledger::new();
    let owner = phases::steady_state(&nodes, &mut ledger).await?;
    phases::freeze_and_resume(&mut nodes, &mut ledger, owner).await?;
    wait_converged(&nodes, NODES, Duration::from_secs(30)).await?;
    quorum::contraction(&nodes, &mut ledger).await?;
    wait_converged(&nodes, NODES, Duration::from_secs(30)).await?;
    let store = temp.path().join("store");
    let successor = fence_cas::late_write(&nodes, &mut ledger, &store).await?;
    let (killed, _) = phases::crash(&mut nodes, &mut ledger, successor).await?;
    let reclaimed = restart::same_identity(&settings, &mut nodes, &mut ledger, killed).await?;
    handover::graceful(&mut nodes, &mut ledger, reclaimed).await?;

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

/// R0：预留端口、互指 seeds、拉起 3 个进程并等 mesh 汇合。
async fn launch(settings: &Settings<'_>) -> Result<Vec<Node>, String> {
    let ports: Vec<Ports> = (0..NODES)
        .map(|_| Ports::reserve())
        .collect::<Result<_, _>>()?;
    let gossip: Vec<String> = ports.iter().map(|port| port.gossip.to_string()).collect();
    let started = Instant::now();
    let mut nodes = Vec::with_capacity(NODES);
    for (index, port) in ports.into_iter().enumerate() {
        let seeds: Vec<&str> = gossip
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .map(|(_, seed)| seed.as_str())
            .collect();
        nodes.push(spawn(settings, index, port, &seeds.join(","))?);
    }
    wait_converged(&nodes, NODES, Duration::from_secs(15)).await?;
    println!("R0 converge={}ms", started.elapsed().as_millis());
    Ok(nodes)
}
