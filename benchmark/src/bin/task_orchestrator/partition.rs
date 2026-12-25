//! T-P：三个 App 共享同一数据源，把进程 2 与另外两个进程之间的 Fabric 双向切断后提交 Normal 与 MapReduce。
//! 数据源对三个进程都可达；判据是每一批任务仍全部完成、结果校验和与预期一致，恢复后 Fabric 重新汇合。

use super::exercise::{self, Case};
use super::fixture::Fixture;
use super::process::Node;
use super::{report, workload};
use kxed_bench::launch::{Cut, Launcher, Plane};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

pub const NODES: usize = 3;
/// gossip 判死与 session 静默回收都在这之内完成；超过即视为规则没有生效。
const SEPARATION_LIMIT: Duration = Duration::from_secs(30);
const ISOLATED: usize = 2;
const MODES: [&str; 2] = ["normal", "map_reduce"];

/// 分区注入依赖 docker 或 ssh 放置的 netfilter；不支持时返回原因，由调用方记 SKIP。
pub fn unsupported(launcher: &Launcher) -> Option<String> {
    launcher.partition_unsupported()
}

pub async fn run(
    launcher: &Launcher,
    url: &str,
    fixture: &Fixture,
    nodes: &mut Vec<Node>,
    case: Case,
) -> Result<(), String> {
    let pids = exercise::launch(launcher, url, fixture, nodes, case).await?;
    let majority: Vec<usize> = (0..NODES).filter(|index| *index != ISOLATED).collect();
    let mut cuts = vec![Cut {
        index: ISOLATED,
        sources: majority.clone(),
    }];
    cuts.extend(majority.iter().map(|&index| Cut {
        index,
        sources: vec![ISOLATED],
    }));
    launcher.partition(&cuts, Plane::Both)?;
    let measured = match separated(&mut nodes[ISOLATED]).await {
        Ok(()) => measure_all(nodes, case, &pids).await,
        Err(error) => Err(error),
    };
    let heal: Vec<Cut> = (0..NODES)
        .map(|index| Cut {
            index,
            sources: Vec::new(),
        })
        .collect();
    let healed = launcher.partition(&heal, Plane::Both);
    measured?;
    healed?;
    exercise::wait_cluster(nodes, NODES).await?;
    println!("TASK_PARTITION healed=true");
    Ok(())
}

/// 规则下发不等于分区生效：等被隔离进程自己看到对端离开再测量，否则这一场景在没有分区时也会通过。
async fn separated(node: &mut Node) -> Result<(), String> {
    let started = Instant::now();
    while started.elapsed() < SEPARATION_LIMIT {
        let (live, sessions) = node.cluster().await?;
        if live < NODES || sessions < NODES - 1 {
            println!(
                "TASK_PARTITION separated_after_ms={} live={live} sessions={sessions}",
                started.elapsed().as_millis()
            );
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(format!(
        "harness: the isolated instance still saw every peer {SEPARATION_LIMIT:?} after the cut; the partition did not take effect"
    ))
}

/// 被切断的进程仍连得上数据源，可能领取并完成一部分任务，因此不要求任何进程必须参与。
async fn measure_all(nodes: &mut [Node], case: Case, pids: &BTreeSet<u32>) -> Result<(), String> {
    let none = BTreeSet::new();
    for mode in MODES {
        let measurement = nodes[0].measure(mode).await?;
        report::verify(
            &measurement,
            workload::PARTITIONS,
            case.checksum,
            pids,
            &none,
            &none,
        )
        .map_err(|error| format!("TASK_PARTITION {mode}: {error}"))?;
        println!(
            "TASK_PARTITION {}",
            kxed::serde_json::json!({
                "mode": mode, "isolated_pid": nodes[ISOLATED].pid, "workers": measurement.workers,
                "elapsed_seconds": measurement.elapsed_seconds, "completed": measurement.completed,
            })
        );
    }
    Ok(())
}
