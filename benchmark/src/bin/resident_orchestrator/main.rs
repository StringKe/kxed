//! Resident 多进程门禁：三个真实 `kxed-resident-node` 进程，验证同一实体在稳态、冻结、quorum 收缩、对称与不可传递分区（R0-R11）、crash、同 NodeId 重启与优雅交接下始终只有一个执行者；
//! 子命令 `rolling`、`storm`、`cold-start`、`self-drain` 各起一个集群跑 R12、R13、R0b 与 R14。
//! 双 owner、过时实例复用与迟到写入都会被账本或存储 CAS 判失败。

mod account;
mod cold_start;
mod fence_cas;
mod handover;
mod http;
mod ledger;
mod partition;
mod phases;
mod probe;
mod process;
mod quorum;
mod restart;
mod rolling;
mod self_drain;
mod storm;
mod vm_suspend;

use kxed_bench::launch::Launcher;
use ledger::Ledger;
use process::{signal, spawn, wait_clean_exit, Node, Ports, Settings};
use std::time::{Duration, Instant};

const NODES: usize = 3;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    kxed_bench::require_release_build();
    let setup = Launcher::from_env().and_then(|launcher| {
        let temp = process::TempWorkspace::new(&launcher.work_root()?)?;
        Ok((launcher, temp))
    });
    let (launcher, temp) = match setup {
        Ok(setup) => setup,
        Err(error) => {
            eprintln!("FAIL {error}");
            std::process::exit(1);
        }
    };
    let mode = std::env::args().nth(1);
    let result = match mode.as_deref() {
        None => run(&launcher, &temp).await,
        Some("account") => account::run(&launcher, &temp).await,
        Some("rolling") => rolling::run(&launcher, &temp).await,
        Some("storm") => storm::run(&launcher, &temp).await,
        Some("cold-start") => cold_start::run(&launcher, &temp).await,
        Some("self-drain") => self_drain::run(&launcher, &temp).await,
        Some("vm-suspend") => vm_suspend::run(&launcher, &temp).await,
        Some(other) => Err(format!(
            "unknown mode {other}; choose account, rolling, self-drain, storm, cold-start or vm-suspend"
        )),
    };
    match result {
        Ok(()) if mode.as_deref() == Some("account") => println!("ACCOUNT PASS"),
        Ok(()) if mode.as_deref() == Some("vm-suspend") => {}
        Ok(()) => println!("RESIDENT PASS"),
        Err(error) => {
            // 失败时保留工作目录：node-*.log 是唯一的进程侧证据。
            eprintln!("FAIL {error}");
            eprintln!("logs kept at {}", temp.path().display());
            std::mem::forget(temp);
            drop(launcher);
            std::process::exit(1);
        }
    }
}

/// docker 模式的信号目标只能取 worker 自报的 PID；local 模式据此核对子进程身份。
async fn identify(nodes: &mut [Node]) -> Result<(), String> {
    for node in nodes.iter_mut().filter(|node| node.is_running()) {
        let probe = http::probe(node.http)
            .await
            .ok_or_else(|| format!("node {} did not answer /probe", node.index))?;
        node.identify(probe.pid)?;
    }
    Ok(())
}

async fn wait_converged(nodes: &[Node], live: usize, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    for node in nodes {
        loop {
            if http::ready(node.ops).await {
                if let Some(text) = http::metrics(node.ops).await {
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

async fn run(launcher: &Launcher, temp: &process::TempWorkspace) -> Result<(), String> {
    let bin = process::node_bin()?;
    println!(
        "RESIDENT_CONFIG {}",
        kxed::serde_json::json!({
            "nodes": NODES, "launcher": launcher.kind(), "launcher_settings": launcher.settings(),
            "instances": launcher.instances(NODES)?,
            "startup_allowance_ms": launcher.startup_allowance().as_millis() as u64,
        })
    );
    let cluster_id = format!(
        "kxed-resident-{}-{}",
        std::process::id(),
        kxed_bench::epoch_ms()
    );
    let settings = Settings {
        launcher,
        bin: &bin,
        store: temp.path(),
        cluster_id: &cluster_id,
        quorum: NODES / 2 + 1,
        upstream: None,
        explicit_identity: true,
    };
    let mut nodes = launch(&settings, NODES).await?;
    let mut ledger = Ledger::new();
    let owner = phases::steady_state(&nodes, &mut ledger).await?;
    phases::freeze_and_resume(&mut nodes, &mut ledger, owner).await?;
    wait_converged(&nodes, NODES, Duration::from_secs(30)).await?;
    quorum::contraction(&nodes, &mut ledger).await?;
    wait_converged(&nodes, NODES, Duration::from_secs(30)).await?;
    partition::scenarios(launcher, &nodes, &mut ledger).await?;
    partition::indirect(launcher, &nodes, &mut ledger).await?;
    let successor = fence_cas::late_write(&nodes, &mut ledger).await?;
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

/// R0：预留端口、互指 seeds、拉起 `count` 个进程并等 mesh 汇合；`count` 为 1 时 seeds 为空，即单进程部署。
async fn launch(settings: &Settings<'_>, count: usize) -> Result<Vec<Node>, String> {
    let ports: Vec<Ports> = (0..count)
        .map(|index| Ports::reserve(settings.launcher, index))
        .collect::<Result<_, _>>()?;
    let gossip: Vec<String> = ports.iter().map(|port| port.gossip.to_string()).collect();
    let started = Instant::now();
    let mut nodes = Vec::with_capacity(count);
    for (index, port) in ports.into_iter().enumerate() {
        let seeds: Vec<&str> = gossip
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .map(|(_, seed)| seed.as_str())
            .collect();
        nodes.push(spawn(settings, index, port, &seeds.join(","))?);
    }
    let startup = Duration::from_secs(15) + settings.launcher.startup_allowance();
    wait_converged(&nodes, count, startup).await?;
    println!("R0 converge={}ms", started.elapsed().as_millis());
    identify(&mut nodes).await?;
    Ok(nodes)
}
