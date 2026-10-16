//! R6：quorum 收缩。3 进程、`fabric.placement.quorum = 2`，冻结两个之后存活者
//! 只剩自己一份视图指纹，放置面必须 fail-closed 而不是继续自己给自己发归属。

use super::http::{self, Outcome};
use super::ledger::Ledger;
use super::phases::{self, ROOM};
use super::probe;
use super::process::{lease_duration, signal, Node};
use std::time::{Duration, Instant};

/// 冷 key：从未被激活过，用来证明 degraded 下的冷激活同样被拒，而不是只有
/// 已激活实体因为租约过期才失败。
const COLD: &str = "room-cold";

/// 探针 TTL 3s（`crates/fabric/src/handle/placement/probe.rs` 的
/// `PLACEMENT_PROBE_TTL`）之后对端才算失联，留一倍余量给一次 gossip 抖动。
const DEGRADE_WINDOW: Duration = Duration::from_secs(8);

/// `/readyz` 翻转需要连续 degraded 满
/// `crates/kxed/src/runtime/placement.rs` 的 `PLACEMENT_DEGRADED_GRACE`（30s），
/// 没有环境变量可以缩短，因此默认跳过，置 `KXED_BENCH_RESIDENT_READYZ=1` 才跑。
const READINESS_GRACE: Duration = Duration::from_secs(30);

pub(super) async fn contraction(nodes: &[Node], ledger: &mut Ledger) -> Result<(), String> {
    // 存活者必须是当前 owner，否则它手上没有已激活实体，`relocated` 也就无从
    // 增长。上一阶段的成员变动可能已经换了 owner，这里现问一次。
    let owner = phases::call_until_ok(
        &nodes[0],
        ledger,
        "R6",
        Instant::now() + Duration::from_secs(20),
    )
    .await?
    .pid;
    let survivor = phases::node_by_pid(nodes, owner)?;
    let frozen: Vec<usize> = (0..nodes.len())
        .filter(|index| *index != survivor)
        .collect();
    let base = probe::baseline(&nodes[survivor], &probe::TEARDOWN_SERIES).await?;
    for index in &frozen {
        let pid = nodes[*index]
            .pid()
            .ok_or("R6: a node to freeze is not running")?;
        signal(pid, "-STOP").await?;
    }
    let frozen_at = Instant::now();
    let alive = &nodes[survivor];
    probe::wait_value(alive, probe::DEGRADED, 1.0, DEGRADE_WINDOW).await?;
    probe::wait_value(alive, probe::DEGRADED_QUORUM, 1.0, Duration::from_secs(2)).await?;
    let degraded_ms = frozen_at.elapsed().as_millis();

    let refused = reject_round(alive, "R6").await?;
    probe::wait_at_least(
        alive,
        probe::LEASE_TEARDOWN,
        base[0] + 1.0,
        lease_duration() + Duration::from_secs(10),
    )
    .await?;
    probe::wait_at_least(
        alive,
        probe::RELOCATED,
        base[1] + 1.0,
        lease_duration() + Duration::from_secs(10),
    )
    .await?;
    readiness(alive, frozen_at).await?;

    let resumed = frozen[0];
    let pid = nodes[resumed]
        .pid()
        .ok_or("R6: the node to resume is not running")?;
    signal(pid, "-CONT").await?;
    let back = Duration::from_secs(30);
    probe::wait_value(&nodes[survivor], probe::DEGRADED, 0.0, back).await?;
    let recovered = phases::call_until_ok(
        &nodes[survivor],
        ledger,
        "R6",
        Instant::now() + Duration::from_secs(30),
    )
    .await?;
    for index in frozen.iter().skip(1) {
        let pid = nodes[*index]
            .pid()
            .ok_or("R6: a frozen node is not running")?;
        signal(pid, "-CONT").await?;
    }
    println!(
        "R6 degraded={degraded_ms}ms reason=quorum unavailable={refused} owner={} calls={}",
        recovered.pid,
        ledger.calls()
    );
    Ok(())
}

/// 一轮拒绝断言：已激活 key 与冷 key 各一次，两次都必须是 `Unavailable`。
/// 成功、超时或中断都说明 degraded 没有把放置面关死。
async fn reject_round(node: &Node, phase: &str) -> Result<u32, String> {
    let hot = http::increment(node.http, ROOM).await;
    let cold = http::increment(node.http, COLD).await;
    let mut refused = 0;
    for (key, outcome) in [(ROOM, hot), (COLD, cold)] {
        match outcome {
            Outcome::Status(503) => refused += 1,
            other => {
                return Err(format!(
                    "{phase}: node {} answered {other:?} for {key} while the placement view was degraded",
                    node.index
                ))
            }
        }
    }
    Ok(refused)
}

/// `/readyz` 的 30s 翻转是可选断言：默认跳过，因为等满 grace 会把 R6 从十几秒
/// 拉到接近一分钟。开启后同时校验 `kxed_placement_readiness` 归零。
async fn readiness(node: &Node, degraded_since: Instant) -> Result<(), String> {
    if std::env::var_os("KXED_BENCH_RESIDENT_READYZ").is_none() {
        println!("R6 readyz=SKIP grace=30s set KXED_BENCH_RESIDENT_READYZ=1 to assert");
        return Ok(());
    }
    let wait = (degraded_since + READINESS_GRACE + Duration::from_secs(2))
        .saturating_duration_since(Instant::now());
    tokio::time::sleep(wait).await;
    match http::ready_status(node.ops).await {
        Some(503) => {}
        other => {
            return Err(format!(
                "R6: node {} answered /readyz {other:?} after {READINESS_GRACE:?} of degraded placement",
                node.index
            ))
        }
    }
    let settle = Duration::from_secs(5);
    probe::wait_value(node, "kxed_placement_readiness", 0.0, settle).await?;
    println!("R6 readyz=503 readiness=0 after={READINESS_GRACE:?}");
    Ok(())
}
