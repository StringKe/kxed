//! R11：不可传递分区。owner A 与 C 互不可达，A-B、B-C 仍通。安全性判据与 R10 相同：账本无回退、
//! 重复或跳号，接管后旧 owner 不再执行，任何 409 直接失败；可用性只作 INFO 输出，用实测替代代码推断。

use super::tally::Tally;
use super::wait_readmitted;
use crate::http::{self, Outcome};
use crate::ledger::Ledger;
use crate::phases::{self, ROOM};
use crate::probe;
use crate::process::Node;
use kxed_bench::launch::{Cut, Launcher, Plane};
use std::cell::Cell;
use std::time::{Duration, Instant};

const PHASE: &str = "R11";
const WINDOW: Duration = Duration::from_secs(30);

struct PerNode {
    ok: Vec<u32>,
    refused: Vec<u32>,
    unknown: Vec<u32>,
}

pub(crate) async fn indirect(
    launcher: &Launcher,
    nodes: &[Node],
    ledger: &mut Ledger,
) -> Result<(), String> {
    if let Some(reason) = launcher.partition_unsupported() {
        println!("{PHASE} partition=SKIP reason={reason:?}");
        return Ok(());
    }
    let result = scenario(launcher, nodes, ledger).await;
    let heal: Vec<Cut> = (0..nodes.len())
        .map(|index| Cut {
            index,
            sources: Vec::new(),
        })
        .collect();
    let healed = launcher.partition(&heal, Plane::Both);
    result?;
    healed?;
    crate::wait_converged(nodes, nodes.len(), Duration::from_secs(30)).await?;
    wait_readmitted(nodes, Duration::from_secs(30)).await?;
    let deadline = Instant::now() + Duration::from_secs(30);
    phases::call_until_ok(&nodes[0], ledger, PHASE, deadline).await?;
    Ok(())
}

async fn scenario(launcher: &Launcher, nodes: &[Node], ledger: &mut Ledger) -> Result<(), String> {
    if nodes.len() != 3 {
        return Err(format!(
            "{PHASE} needs exactly 3 nodes, got {}",
            nodes.len()
        ));
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    let owner_pid = phases::call_until_ok(&nodes[0], ledger, PHASE, deadline)
        .await?
        .pid;
    let owner = phases::node_by_pid(nodes, owner_pid)?;
    let cut = (owner + 1) % 3;
    let bridge = (owner + 2) % 3;
    let cuts = [
        Cut {
            index: owner,
            sources: vec![cut],
        },
        Cut {
            index: cut,
            sources: vec![owner],
        },
    ];
    launcher.partition(&cuts, Plane::Both)?;
    let cut_at = Instant::now();
    let running = Cell::new(true);
    let ((tally, per_node), samples) = tokio::try_join!(
        calls(nodes, ledger, owner_pid, cut_at, &running),
        sample(nodes, &running),
    )?;
    if tally.isolated_after_takeover > 0 {
        return Err(format!(
            "{PHASE}: the original owner executed {} call(s) after another node had taken over",
            tally.isolated_after_takeover
        ));
    }
    println!(
        "{PHASE} indirect owner={owner} bridge={bridge} cut={cut} ok_by_node={:?} refused_by_node={:?} unknown_by_node={:?} degraded_max={:?} silent_max={:?} excluded_max={:?} owner_changed={} successor={:?} calls={}",
        per_node.ok,
        per_node.refused,
        per_node.unknown,
        samples[0],
        samples[1],
        samples[2],
        tally.successor.is_some(),
        tally.successor,
        ledger.calls()
    );
    Ok(())
}

/// 从三个进程轮流调用同一 key；连不上与超时可能已执行，按结果未知记账，409 说明失去归属的进程仍写入。
async fn calls(
    nodes: &[Node],
    ledger: &mut Ledger,
    owner: u32,
    cut_at: Instant,
    running: &Cell<bool>,
) -> Result<(Tally, PerNode), String> {
    let mut tally = Tally::default();
    let mut per_node = PerNode {
        ok: vec![0; nodes.len()],
        refused: vec![0; nodes.len()],
        unknown: vec![0; nodes.len()],
    };
    let result = async {
        while cut_at.elapsed() < WINDOW {
            for node in nodes {
                let sent = cut_at.elapsed();
                match http::increment(node.http, ROOM).await {
                    Outcome::Reply(reply) => {
                        ledger.record(PHASE, reply)?;
                        tally.executed(reply.pid, owner, sent, cut_at.elapsed());
                        per_node.ok[node.index] += 1;
                    }
                    Outcome::Status(503) => per_node.refused[node.index] += 1,
                    Outcome::Status(504 | 502) | Outcome::Unreachable | Outcome::Lost => {
                        ledger.unknown();
                        per_node.unknown[node.index] += 1;
                    }
                    Outcome::Status(other) => {
                        return Err(format!(
                            "{PHASE}: node {} answered HTTP {other}",
                            node.index
                        ))
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        Ok(())
    }
    .await;
    running.set(false);
    result.map(|()| (tally, per_node))
}

/// 每 50ms 采样一次，返回各进程 degraded、静默与排除计数的最大值。
async fn sample(nodes: &[Node], running: &Cell<bool>) -> Result<[Vec<f64>; 3], String> {
    let mut maxima: [Vec<f64>; 3] = [
        vec![0.0; nodes.len()],
        vec![0.0; nodes.len()],
        vec![0.0; nodes.len()],
    ];
    while running.get() {
        for node in nodes {
            let series = [probe::DEGRADED, probe::SILENT_PEERS, probe::EXCLUDED_PEERS];
            let values = probe::baseline(node, &series).await?;
            for (maximum, value) in maxima.iter_mut().zip(values) {
                maximum[node.index] = maximum[node.index].max(value);
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(maxima)
}
