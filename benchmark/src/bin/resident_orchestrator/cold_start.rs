//! R0b：seeds 不可达的冷启动。先只拉起 node 0，它的 seeds 指向另外两个尚未启动的进程的 gossip 地址，
//! 凑不齐 quorum 2，Resident 调用只能得到 503（`Unavailable`），任何成功应答都是孤立进程自认 owner；
//! 再拉起另外两个进程，seeds 变得可达，集群汇合，同一实体的计数从 1 开始连续。

use crate::http::{self, Outcome};
use crate::ledger::Ledger;
use crate::phases::{call_until_ok, ROOM};
use crate::process::{self, signal, spawn, wait_clean_exit, Node, Ports, Settings, TempWorkspace};
use crate::{identify, probe, wait_converged, NODES};
use kxed_bench::launch::Launcher;
use std::time::{Duration, Instant};

/// 覆盖 bootstrapping 的等待、一次 `call_timeout`（2s）与接管门控的锚点，孤立进程在这段时间里不能给出应答。
const ISOLATED: Duration = Duration::from_secs(8);
const SETTLE: Duration = Duration::from_secs(30);

pub(super) async fn run(launcher: &Launcher, temp: &TempWorkspace) -> Result<(), String> {
    let bin = process::node_bin()?;
    let cluster_id = format!(
        "kxed-cold-{}-{}",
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
    let mut ports: Vec<Ports> = (0..NODES)
        .map(|index| Ports::reserve(launcher, index))
        .collect::<Result<_, _>>()?;
    let gossip: Vec<String> = ports.iter().map(|port| port.gossip.to_string()).collect();
    let seeds = |index: usize| {
        (0..NODES)
            .filter(|other| *other != index)
            .map(|other| gossip[other].as_str())
            .collect::<Vec<_>>()
            .join(",")
    };
    let pending = ports.split_off(1);
    let mut nodes = vec![spawn(&settings, 0, ports.remove(0), &seeds(0))?];
    let unavailable = isolated(&nodes[0]).await?;

    let joined = Instant::now();
    for (offset, port) in pending.into_iter().enumerate() {
        let index = offset + 1;
        nodes.push(spawn(&settings, index, port, &seeds(index))?);
    }
    wait_converged(&nodes, NODES, SETTLE + launcher.startup_allowance()).await?;
    let converge_ms = joined.elapsed().as_millis();
    identify(&mut nodes).await?;
    let mut ledger = Ledger::new();
    let mut owner = None;
    for node in &nodes {
        let reply = call_until_ok(node, &mut ledger, "R0b", Instant::now() + SETTLE).await?;
        if *owner.get_or_insert(reply.pid) != reply.pid {
            return Err(format!(
                "R0b: two executors after the join: {owner:?} and {}",
                reply.pid
            ));
        }
    }
    probe::wait_single_active(&nodes, Duration::from_secs(20)).await?;
    for node in &nodes {
        signal(node.pid().ok_or("R0b: a running node has no pid")?, "-TERM").await?;
    }
    wait_clean_exit(&mut nodes, Duration::from_secs(20)).await?;
    println!(
        "R0b isolated={}ms unavailable={unavailable} converge={converge_ms}ms owner={} calls={}",
        ISOLATED.as_millis(),
        owner.unwrap_or_default(),
        ledger.calls()
    );
    Ok(())
}

/// 孤立期间持续调用：503 计数，进程还没起 HTTP 时连不上，其余结局都判失败；至少要有一次 503。
async fn isolated(node: &Node) -> Result<u32, String> {
    let until = Instant::now() + ISOLATED;
    let mut unavailable = 0u32;
    while Instant::now() < until {
        match http::increment(node.http, ROOM).await {
            Outcome::Status(503) => unavailable += 1,
            Outcome::Unreachable => {}
            Outcome::Reply(reply) => {
                return Err(format!(
                    "R0b: pid {} executed a call without reaching quorum (value {})",
                    reply.pid, reply.value
                ))
            }
            other => {
                return Err(format!(
                    "R0b: the isolated node answered {other:?} instead of 503"
                ))
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    if unavailable == 0 {
        return Err("R0b: the isolated node never answered a call".into());
    }
    if http::ready(node.ops).await {
        return Err("R0b: the isolated node reported /readyz 200 without quorum".into());
    }
    Ok(unavailable)
}
