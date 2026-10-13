//! R8：同 NodeId 重启。HRW 只按 `NodeId` 打分（`crates/fabric/src/placement/mod.rs`
//! 的 `hrw_score`），因此被 SIGKILL 的进程用同一个 NodeId、递增一代重新拉起
//! 之后必须重新赢回同一个 key，并且只能经接管握手从现任手里拿回来。

use super::ledger::Ledger;
use super::phases;
use super::probe;
use super::process::{respawn, Node, Settings};
use std::time::{Duration, Instant};

pub(super) async fn same_identity(
    settings: &Settings<'_>,
    nodes: &mut [Node],
    ledger: &mut Ledger,
    killed: usize,
) -> Result<u32, String> {
    let node_id = nodes[killed]
        .node_id()
        .ok_or("R8: the killed node has no explicit fabric.node_id")?
        .to_string();
    let live = nodes.len();
    let started = Instant::now();
    respawn(settings, nodes, killed)?;
    super::wait_converged(nodes, live, Duration::from_secs(30)).await?;
    let restart_ms = started.elapsed().as_millis();
    super::identify(&mut nodes[killed..=killed]).await?;
    let restarted = nodes[killed]
        .pid()
        .ok_or("R8: the restarted node has no pid")?;
    let settle = Duration::from_secs(10);
    probe::wait_value(&nodes[killed], probe::UNSTABLE_IDENTITY, 0.0, settle).await?;

    let owner = reclaim(nodes, ledger, killed, restarted).await?;
    let holder = probe::wait_single_active(nodes, Duration::from_secs(20)).await?;
    if holder != killed {
        return Err(format!(
            "R8: node {holder} holds the entity but the restarted node {killed} won the HRW draw"
        ));
    }
    let claims = probe::baseline(&nodes[killed], &probe::CLAIM_SERIES).await?;
    if claims[0] + claims[1] < 1.0 {
        return Err(format!(
            "R8: the restarted node never completed a takeover handshake (released {} absent {})",
            claims[0], claims[1]
        ));
    }
    // 本 harness 的 takeover window 是 1s，短于 `PLACEMENT_PROBE_TTL` 加一个推送
    // 间隔，因此集群进程的冷激活不得走零 RTT 捷径，必须每次都握手。
    let skipped = probe::value(&nodes[killed], probe::CLAIM_SKIPPED).await?;
    if skipped != 0.0 {
        return Err(format!(
            "R8: the restarted node skipped the takeover handshake {skipped} times"
        ));
    }
    println!(
        "R8 node_id={node_id} restart={restart_ms}ms owner={owner} released={} absent={} skipped=0 fence={} calls={}",
        claims[0],
        claims[1],
        ledger.fence(),
        ledger.calls()
    );
    Ok(owner)
}

/// 重启后向全部进程轮流发调用，直到归属稳定回到重启进程。接管握手完成前的
/// `Unavailable` 由 `call_until_ok` 吸收，这里只判定最终执行者。
async fn reclaim(
    nodes: &[Node],
    ledger: &mut Ledger,
    killed: usize,
    restarted: u32,
) -> Result<u32, String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut settled = 0usize;
    loop {
        for node in nodes.iter() {
            let reply = phases::call_until_ok(node, ledger, "R8", deadline).await?;
            if reply.pid == restarted {
                settled += 1;
            } else {
                settled = 0;
            }
        }
        if settled >= nodes.len() * 2 {
            return Ok(restarted);
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "R8: node {killed} did not reclaim the entity as pid {restarted}"
            ));
        }
    }
}
