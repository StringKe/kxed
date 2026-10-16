//! R12：按新 NodeId 逐个替换的滚动发布。三个不带 `fabric.node_id` 的进程组成集群，多个 key 持续调用期间依次
//! SIGTERM 原进程、等它以 0 退出，再在同一槽位拉起新身份进程并等集群回到 3 live 非 degraded。每个 key 的账本
//! 要求计数连续、换 owner 时 fence 严格上升；全部替换后只有新进程执行调用，存储值与最后一次应答一致。

mod driver;

use crate::http::{self, Outcome};
use crate::ledger::Ledger;
use crate::process::{self, signal, wait_clean_exit, wait_exit, Node, Settings, TempWorkspace};
use crate::{identify, launch, probe, wait_converged};
use driver::{KeyReport, Load};
use kxed_bench::launch::Launcher;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

const NODES: usize = 3;
const KEYS: usize = 6;
/// 与 R9 同口径：一次优雅交接至多 4 次结果未知，每个 key 每轮替换各给一份。
const MAX_UNKNOWN_PER_ROLL: u64 = 4;
const PROGRESS: Duration = Duration::from_secs(30);
const EXIT: Duration = Duration::from_secs(20);

pub(super) async fn run(launcher: &Launcher, temp: &TempWorkspace) -> Result<(), String> {
    let bin = process::node_bin()?;
    let cluster_id = format!(
        "kxed-rolling-{}-{}",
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
        explicit_identity: false,
    };
    let mut nodes = launch(&settings, NODES).await?;
    fresh_identity(&nodes).await?;
    let original = pids(&nodes)?;
    let keys: Vec<String> = (0..KEYS).map(|index| format!("roll-{index}")).collect();
    let load = Load::new(&keys, nodes.iter().map(|node| node.http).collect());
    let callers = load.spawn();
    let converge = Duration::from_secs(30) + launcher.startup_allowance();
    load.progress("R12 warm-up", PROGRESS + converge).await?;

    let mut replaced = [false; NODES];
    for roll in 0..NODES {
        let leaving = busiest(&nodes, &replaced, &load.owners());
        let retired = nodes[leaving]
            .pid()
            .ok_or("R12: a running node has no pid")?;
        load.retire(nodes[leaving].http);
        load.settle_in_flight("R12").await?;
        signal(retired, "-TERM").await?;
        let terminated = Instant::now();
        wait_exit(&mut nodes[leaving], EXIT).await?;
        let exit_ms = terminated.elapsed().as_millis();
        process::respawn(&settings, &mut nodes, leaving)?;
        wait_converged(&nodes, NODES, converge).await?;
        identify(&mut nodes[leaving..=leaving]).await?;
        fresh_identity(&nodes[leaving..=leaving]).await?;
        replaced[leaving] = true;
        load.enlist(nodes[leaving].http);
        load.progress(&format!("R12 roll {roll}"), PROGRESS).await?;
        println!(
            "R12 roll={roll} retired_pid={retired} exit=0 exit_ms={exit_ms} joined_pid={}",
            nodes[leaving].pid().unwrap_or_default()
        );
    }

    load.stop();
    let mut reports = Vec::with_capacity(KEYS);
    for caller in callers {
        reports.push(
            caller
                .await
                .map_err(|error| format!("R12: caller panicked: {error}"))?,
        );
    }
    load.failure()?;
    let current = pids(&nodes)?;
    let mut total = KeyReport::default();
    for (key, (mut ledger, report)) in keys.iter().zip(reports) {
        verify_key(&nodes, key, &mut ledger, &report, &original, &current).await?;
        total.ok += report.ok;
        total.unavailable += report.unavailable;
        total.unknown += report.unknown;
    }
    for node in &nodes {
        let undersized = probe::value(node, "kxed_fabric_placement_quorum_undersized").await?;
        if undersized != 0.0 {
            return Err(format!(
                "R12: node {} still counts departed identities toward the live high-water mark",
                node.index
            ));
        }
        signal(node.pid().ok_or("R12: a running node has no pid")?, "-TERM").await?;
    }
    wait_clean_exit(&mut nodes, EXIT).await?;
    println!(
        "R12 rolls={NODES} keys={KEYS} ok={} unavailable={} unknown={} clean_exit=true",
        total.ok, total.unavailable, total.unknown
    );
    Ok(())
}

/// 不设 `fabric.node_id` 的进程报告 `kxed_placement_unstable_identity = 1`，确认它确实以新身份加入。
async fn fresh_identity(nodes: &[Node]) -> Result<(), String> {
    for node in nodes {
        if probe::value(node, probe::UNSTABLE_IDENTITY).await? != 1.0 {
            return Err(format!(
                "R12: node {} runs with an explicit fabric.node_id",
                node.index
            ));
        }
    }
    Ok(())
}

fn pids(nodes: &[Node]) -> Result<BTreeSet<u32>, String> {
    nodes
        .iter()
        .map(|node| {
            node.pid()
                .ok_or_else(|| format!("R12: node {} has no pid", node.index))
        })
        .collect()
}

/// 下一个退役的原进程取当前持有 key 最多的一个，让每一轮都尽量带走在用的实体。
fn busiest(nodes: &[Node], replaced: &[bool], owners: &[u32]) -> usize {
    (0..nodes.len())
        .filter(|index| !replaced[*index])
        .max_by_key(|index| {
            let pid = nodes[*index].pid();
            let held = owners.iter().filter(|owner| Some(**owner) == pid).count();
            (held, std::cmp::Reverse(*index))
        })
        .expect("a roll always has an original node left")
}

/// 每个 key 至少换过一次 owner，最后一次写入由新进程执行，存储里的 fence 与值等于这次应答。
async fn verify_key(
    nodes: &[Node],
    key: &str,
    ledger: &mut Ledger,
    report: &KeyReport,
    original: &BTreeSet<u32>,
    current: &BTreeSet<u32>,
) -> Result<(), String> {
    let budget = MAX_UNKNOWN_PER_ROLL * NODES as u64;
    if report.unknown > budget {
        return Err(format!(
            "R12: {key} saw {} unknown results, the budget is {budget}",
            report.unknown
        ));
    }
    if report.executors.len() < 2 {
        return Err(format!(
            "R12: {key} never changed owner although every original node left: {:?}",
            report.executors
        ));
    }
    let started = Instant::now();
    let reply = loop {
        match http::increment(nodes[0].http, key).await {
            Outcome::Reply(reply) => {
                ledger.record("R12 final", reply)?;
                break reply;
            }
            Outcome::Status(503) => {}
            Outcome::Status(502 | 504) => ledger.unknown(),
            other => return Err(format!("R12 final: {key} answered {other:?}")),
        }
        if started.elapsed() >= PROGRESS {
            return Err(format!("R12 final: {key} got no reply"));
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    if original.contains(&reply.pid) || !current.contains(&reply.pid) {
        return Err(format!(
            "R12: {key} was executed by pid {}, not by a replacement",
            reply.pid
        ));
    }
    let stored = http::stored(nodes[0].http, key)
        .await
        .ok_or_else(|| format!("R12: /stored/{key} did not answer"))?;
    if (stored.fence, stored.value) != (reply.fence, reply.value) {
        return Err(format!(
            "R12: {key} stored fence {} value {} but the last reply was fence {} value {}",
            stored.fence, stored.value, reply.fence, reply.value
        ));
    }
    Ok(())
}
