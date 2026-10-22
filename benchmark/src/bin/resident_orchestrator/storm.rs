//! R13：再平衡风暴。三个显式身份的进程轮流被 SIGKILL，并立即以同一 NodeId、下一代拉起，相邻两次 kill
//! 只隔一个 `lease_duration`，期间从存活进程持续调用同一实体。账本不回退、不重复、不跳号；风暴结束后
//! 集群收敛到一个 active，计数从存储值延续（`activate` 从存储重建），存储的 fence 与 value 等于最后一次应答。

use crate::http::{self, Outcome};
use crate::ledger::Ledger;
use crate::phases::{call_until_ok, ROOM};
use crate::process::{
    self, lease_duration, signal, wait_clean_exit, Node, Settings, TempWorkspace,
};
use crate::{identify, launch, probe, wait_converged, NODES};
use kxed_bench::launch::Launcher;
use std::time::{Duration, Instant};

/// 每个进程被杀两次：风暴覆盖 owner 与非 owner，也覆盖「刚重启的进程再次被杀」。
const ROUNDS: usize = NODES * 2;
const SETTLE: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Tally {
    ok: u32,
    unavailable: u32,
    unknown: u32,
}

pub(super) async fn run(launcher: &Launcher, temp: &TempWorkspace) -> Result<(), String> {
    let bin = process::node_bin()?;
    let cluster_id = format!(
        "kxed-storm-{}-{}",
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
    for node in &nodes {
        call_until_ok(node, &mut ledger, "R13 warm-up", Instant::now() + SETTLE).await?;
    }
    let started = Instant::now();
    let mut tally = Tally::default();
    for round in 0..ROUNDS {
        let target = round % NODES;
        let pid = answering_pid(&mut nodes[target]).await?;
        signal(pid, "-KILL").await?;
        nodes[target].forget();
        process::respawn(&settings, &mut nodes, target)?;
        drive(
            &nodes,
            &mut ledger,
            &mut tally,
            Instant::now() + lease_duration(),
        )
        .await?;
    }
    let storm_ms = started.elapsed().as_millis();
    wait_converged(&nodes, NODES, SETTLE + launcher.startup_allowance()).await?;
    identify(&mut nodes).await?;
    let owner = settle(&nodes, &mut ledger).await?;
    let holder = probe::wait_single_active(&nodes, Duration::from_secs(20)).await?;
    if nodes[holder].pid() != Some(owner.pid) {
        return Err(format!(
            "R13: node {holder} holds the entity but pid {} answered the calls",
            owner.pid
        ));
    }
    let stored = probe::stored(&nodes[0], ROOM).await?;
    if (stored.fence, stored.value) != (owner.fence, owner.value) {
        return Err(format!(
            "R13: stored fence {} value {} but the last reply was fence {} value {}",
            stored.fence, stored.value, owner.fence, owner.value
        ));
    }
    for node in &nodes {
        signal(node.pid().ok_or("R13: a running node has no pid")?, "-TERM").await?;
    }
    wait_clean_exit(&mut nodes, Duration::from_secs(20)).await?;
    println!(
        "R13 rounds={ROUNDS} storm={storm_ms}ms ok={} unavailable={} unknown={} owner={} fence={} calls={}",
        tally.ok,
        tally.unavailable,
        tally.unknown,
        owner.pid,
        ledger.fence(),
        ledger.calls()
    );
    Ok(())
}

/// 被杀的目标必须先自报 PID：docker 放置只能按 worker 自报的 PID 发信号，刚拉起、还没起 HTTP 的进程等它应答。
async fn answering_pid(node: &mut Node) -> Result<u32, String> {
    let deadline = Instant::now() + SETTLE;
    loop {
        if let Some(probe) = http::probe(node.http).await {
            node.identify(probe.pid)?;
            return Ok(probe.pid);
        }
        if Instant::now() >= deadline {
            return Err(format!("R13: node {} never answered /probe", node.index));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// 一个租约内向全部进程轮流调用；正在重启的进程连不上不算失败，其余结局都进账本。
/// 租约到点时放弃仍在等应答的调用并按结果未知记账，kill 的节奏因此不被慢调用拖长。
async fn drive(
    nodes: &[Node],
    ledger: &mut Ledger,
    tally: &mut Tally,
    until: Instant,
) -> Result<(), String> {
    while Instant::now() < until {
        for node in nodes {
            let remaining = until.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let outcome = tokio::time::timeout(remaining, http::increment(node.http, ROOM))
                .await
                .unwrap_or(Outcome::Lost);
            match outcome {
                Outcome::Reply(reply) => {
                    ledger.record("R13", reply)?;
                    tally.ok += 1;
                }
                Outcome::Status(503) => tally.unavailable += 1,
                Outcome::Status(502 | 504) | Outcome::Lost => {
                    ledger.unknown();
                    tally.unknown += 1;
                }
                Outcome::Unreachable => {}
                Outcome::Status(other) => {
                    return Err(format!("R13: node {} answered HTTP {other}", node.index))
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    Ok(())
}

/// 风暴之后每个进程连续两轮都由同一个 pid 应答，才算归属重新收敛。
async fn settle(nodes: &[Node], ledger: &mut Ledger) -> Result<http::CounterReply, String> {
    let deadline = Instant::now() + SETTLE;
    let mut streak = 0usize;
    let mut last: Option<http::CounterReply> = None;
    loop {
        for node in nodes {
            let reply = call_until_ok(node, ledger, "R13 settle", deadline).await?;
            streak = match last {
                Some(previous) if previous.pid == reply.pid => streak + 1,
                _ => 1,
            };
            last = Some(reply);
        }
        if streak >= nodes.len() * 2 {
            return last.ok_or_else(|| "R13: no reply after the storm".into());
        }
        if Instant::now() >= deadline {
            return Err("R13: the owner did not settle after the storm".into());
        }
    }
}
