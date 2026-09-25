//! R10：网络分区。丢弃当前 owner 与其余进程之间的 Fabric 入站包，依次只切 TCP session、
//! 只切 UDP gossip、两者都切，以及只切 owner 的入站方向。分区期间持续从三个进程调用同一
//! key 由账本判定执行者唯一，同时轮询放置面，判定两侧不会同时成立 agreement。

use super::http::{self, Outcome};
use super::ledger::Ledger;
use super::phases::{self, ROOM};
use super::probe;
use super::process::Node;
use kxed_bench::launch::{Cut, Launcher, Plane};
use std::cell::Cell;
use std::time::{Duration, Instant};

/// 覆盖探针 TTL、gossip 判死与接管窗口。
const WINDOW: Duration = Duration::from_secs(15);
/// `PLACEMENT_PROBE_TTL`（3s）加一次视图刷新：此前少数派仍持有分区前收到的新鲜指纹。
const AGREEMENT_SETTLE: Duration = Duration::from_secs(4);

/// `(平面, 双向, 多数派必须接管)`。只切 session 或只切入站时，被隔离进程的 gossip 仍到达
/// 多数派，它留在多数派的成员视图里并保持 HRW owner，该 key 在分区期间不可用，不断言接管。
const SCENARIOS: [(Plane, bool, bool); 4] = [
    (Plane::Session, true, false),
    (Plane::Gossip, true, true),
    (Plane::Both, true, true),
    (Plane::Both, false, false),
];

pub(super) async fn scenarios(
    launcher: &Launcher,
    nodes: &[Node],
    ledger: &mut Ledger,
) -> Result<(), String> {
    if let Some(reason) = launcher.partition_unsupported() {
        println!("R10 partition=SKIP reason={reason:?}");
        return Ok(());
    }
    for (plane, both_ways, takeover) in SCENARIOS {
        let result = scenario(launcher, nodes, ledger, plane, both_ways, takeover).await;
        let heal: Vec<Cut> = (0..nodes.len())
            .map(|index| Cut {
                index,
                sources: Vec::new(),
            })
            .collect();
        let healed = launcher.partition(&heal, plane);
        result?;
        healed?;
        super::wait_converged(nodes, nodes.len(), Duration::from_secs(30)).await?;
        let deadline = Instant::now() + Duration::from_secs(30);
        phases::call_until_ok(&nodes[0], ledger, "R10", deadline).await?;
    }
    Ok(())
}

async fn scenario(
    launcher: &Launcher,
    nodes: &[Node],
    ledger: &mut Ledger,
    plane: Plane,
    both_ways: bool,
    takeover: bool,
) -> Result<(), String> {
    let label = format!(
        "R10 plane={} direction={}",
        plane.name(),
        if both_ways { "both" } else { "inbound" }
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    let owner = phases::call_until_ok(&nodes[0], ledger, "R10", deadline)
        .await?
        .pid;
    let isolated = phases::node_by_pid(nodes, owner)?;
    let majority: Vec<usize> = (0..nodes.len())
        .filter(|index| *index != isolated)
        .collect();
    let mut cuts = vec![Cut {
        index: isolated,
        sources: majority.clone(),
    }];
    if both_ways {
        cuts.extend(majority.iter().map(|&index| Cut {
            index,
            sources: vec![isolated],
        }));
    }
    launcher.partition(&cuts, plane)?;
    let cut_at = Instant::now();
    let running = Cell::new(true);
    let (tally, agreement) = tokio::try_join!(
        calls(nodes, ledger, owner, cut_at, &running, &label),
        agreement(nodes, isolated, cut_at, &running, &label),
    )?;
    if !agreement.minority_degraded_at_end {
        return Err(format!(
            "{label}: isolated node {isolated} still held placement agreement when the window closed"
        ));
    }
    if takeover && tally.takeover_ms.is_none() {
        return Err(format!(
            "{label}: the majority never executed a call within {WINDOW:?}"
        ));
    }
    // 不接管时多数派放置面仍非 degraded，被隔离 owner 只能由 silent peers 看出来。
    if let Some(index) = majority
        .iter()
        .find(|index| !takeover && agreement.silent_max[**index] < 1.0)
    {
        return Err(format!(
            "{label}: node {index} never reported the isolated owner as a silent placement peer"
        ));
    }
    println!(
        "{label} isolated={isolated} minority_degraded_ms={} overlap_ms={} silent_max={:?} isolated_executed={} takeover_ms={} successor={:?} refused={} unknown={} calls={}",
        agreement.minority_degraded_ms.map_or(-1, |ms| ms as i64),
        agreement.overlap_ms,
        agreement.silent_max,
        tally.isolated_executed,
        tally.takeover_ms.map_or(-1, |ms| ms as i64),
        tally.successor,
        tally.refused,
        tally.unknown,
        ledger.calls()
    );
    Ok(())
}

/// 按执行者 pid 计数：经多数派进程转发给被隔离 owner 执行的调用仍算被隔离一侧。
#[derive(Default)]
struct Tally {
    isolated_executed: u32,
    takeover_ms: Option<u128>,
    successor: Option<u32>,
    refused: u32,
    unknown: u32,
}

/// 连不上与超时都可能已经执行，按结果未知记账；存储 CAS 拒绝（409）说明有进程在失去
/// 归属后仍执行了调用，直接失败。
async fn calls(
    nodes: &[Node],
    ledger: &mut Ledger,
    owner: u32,
    cut_at: Instant,
    running: &Cell<bool>,
    label: &str,
) -> Result<Tally, String> {
    let mut tally = Tally::default();
    let result = async {
        while cut_at.elapsed() < WINDOW {
            for node in nodes {
                match http::increment(node.http, ROOM).await {
                    Outcome::Reply(reply) => {
                        ledger.record("R10", reply)?;
                        if reply.pid == owner {
                            tally.isolated_executed += 1;
                        } else {
                            tally.successor = Some(reply.pid);
                            tally
                                .takeover_ms
                                .get_or_insert(cut_at.elapsed().as_millis());
                        }
                    }
                    Outcome::Status(503) => tally.refused += 1,
                    Outcome::Status(504) | Outcome::Status(502) | Outcome::Unreachable => {
                        ledger.unknown();
                        tally.unknown += 1;
                    }
                    Outcome::Status(other) => {
                        return Err(format!(
                            "{label}: node {} answered HTTP {other}",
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
    result.map(|()| tally)
}

struct Agreement {
    minority_degraded_ms: Option<u128>,
    minority_degraded_at_end: bool,
    overlap_ms: u128,
    silent_max: Vec<f64>,
}

/// 非 degraded 即该进程的 `PlacementAgreement` 成立。
async fn agreement(
    nodes: &[Node],
    isolated: usize,
    cut_at: Instant,
    running: &Cell<bool>,
    label: &str,
) -> Result<Agreement, String> {
    let mut observed = Agreement {
        minority_degraded_ms: None,
        minority_degraded_at_end: false,
        overlap_ms: 0,
        silent_max: vec![0.0; nodes.len()],
    };
    while running.get() {
        let mut agreed = Vec::with_capacity(nodes.len());
        for node in nodes {
            let sample = probe::baseline(node, &[probe::DEGRADED, probe::SILENT_PEERS]).await?;
            agreed.push(sample[0] == 0.0);
            let silent = &mut observed.silent_max[node.index];
            *silent = silent.max(sample[1]);
        }
        let elapsed = cut_at.elapsed();
        let minority = agreed[isolated];
        let majority = (0..nodes.len()).any(|index| index != isolated && agreed[index]);
        if minority && majority {
            observed.overlap_ms = elapsed.as_millis();
            if elapsed > AGREEMENT_SETTLE {
                return Err(format!(
                    "{label}: both sides of the partition held placement agreement {}ms after the cut",
                    elapsed.as_millis()
                ));
            }
        }
        if !minority {
            observed
                .minority_degraded_ms
                .get_or_insert(elapsed.as_millis());
        }
        observed.minority_degraded_at_end = !minority;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(observed)
}
