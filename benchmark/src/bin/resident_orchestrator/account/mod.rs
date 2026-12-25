//! C1 账号长连接：`Account` 实体激活时连上 [`Upstream`] 并持有连接发心跳。N=1 覆盖冻结恢复与 crash 后同身份重启；N=3 覆盖 SIGSTOP 接管、SIGCONT 后前任 owner 收口与 SIGKILL 接管。
//! 判定只看假账号服务的记录：新激活 HELLO 之后前任连接不得再有心跳，前任连接必须关闭；冻结期间前任连接由内核保持打开，这段重叠只报告不判失败。

mod upstream;

use super::http::{self, Outcome};
use super::phases::node_by_pid;
use super::process::{self, Node, Settings, signal, wait_clean_exit};
use std::time::{Duration, Instant};
use upstream::Upstream;

const ACCOUNT: &str = "account-1";
/// 前任 owner 恢复运行后关闭上游连接的时间上限：租约已到期，watch loop 在单个 100ms 周期内撤销归属，预留 10 倍余量。
const CLOSE_AFTER_RESUME: Duration = Duration::from_secs(1);

pub(super) async fn run(
    launcher: &kxed_bench::launch::Launcher,
    temp: &process::TempWorkspace,
) -> Result<(), String> {
    if launcher.isolated() {
        return Err("the account scenario needs the local launcher: the fake account service listens on loopback".into());
    }
    let (upstream, addr) = Upstream::start().await?;
    let bin = process::node_bin()?;
    for count in [1usize, 3] {
        let cluster_id = format!(
            "kxed-account-{count}-{}-{}",
            std::process::id(),
            kxed_bench::epoch_ms()
        );
        let store = temp.path().join(format!("n{count}"));
        std::fs::create_dir_all(&store).map_err(|error| error.to_string())?;
        let settings = Settings {
            launcher,
            bin: &bin,
            store: &store,
            cluster_id: &cluster_id,
            quorum: count / 2 + 1,
            upstream: Some(addr.to_string()),
            explicit_identity: true,
        };
        let id = format!("{ACCOUNT}-n{count}");
        let mut nodes = super::launch(&settings, count).await?;
        if count == 1 {
            single(&settings, &mut nodes, &upstream, &id).await?;
        } else {
            cluster(&mut nodes, &upstream, &id).await?;
        }
        for node in &nodes {
            if let Some(pid) = node.pid() {
                signal(pid, "-TERM").await?;
            }
        }
        wait_clean_exit(&mut nodes, Duration::from_secs(20)).await?;
        wait_closed(&upstream, &id, Duration::from_secs(2)).await?;
        report(&upstream, &id, count)?;
    }
    Ok(())
}

async fn ping_until(node: &Node, id: &str, deadline: Instant) -> Result<(u32, u64), String> {
    loop {
        match http::account(node.http, id).await {
            Outcome::Reply(reply) => return Ok((reply.pid, reply.fence)),
            Outcome::Status(502..=504) | Outcome::Unreachable | Outcome::Lost => {}
            Outcome::Status(other) => {
                return Err(format!("node {} answered HTTP {other}", node.index));
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "node {} did not reach the account before the deadline",
                node.index
            ));
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn open(upstream: &Upstream, id: &str) -> Vec<(u32, u64)> {
    upstream
        .connections(id)
        .iter()
        .filter(|c| c.closed.is_none())
        .map(|c| (c.pid, c.fence))
        .collect()
}

async fn wait_closed(upstream: &Upstream, id: &str, within: Duration) -> Result<(), String> {
    let deadline = Instant::now() + within;
    while !open(upstream, id).is_empty() {
        if Instant::now() >= deadline {
            return Err(format!(
                "{id}: connections still open after exit: {:?}",
                open(upstream, id)
            ));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Ok(())
}

/// 前任激活的连接在 `within` 内关闭；返回关闭距 `since` 的时长。
async fn wait_old_closed(
    upstream: &Upstream,
    id: &str,
    old: (u32, u64),
    since: Instant,
    within: Duration,
) -> Result<Duration, String> {
    let deadline = since + within;
    loop {
        let closed = upstream
            .connections(id)
            .iter()
            .find(|c| (c.pid, c.fence) == old)
            .and_then(|c| c.closed);
        if let Some(closed) = closed {
            return Ok(closed.saturating_duration_since(since));
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "{id}: the connection of pid {} fence {} stayed open {}ms after it lost ownership",
                old.0,
                old.1,
                within.as_millis()
            ));
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// N=1：冻结再恢复后只剩当前激活的连接；SIGKILL 后同身份重启，新激活 fence 更大，内核已关闭前任连接。
async fn single(
    settings: &Settings<'_>,
    nodes: &mut [Node],
    upstream: &Upstream,
    id: &str,
) -> Result<(), String> {
    let first = ping_until(&nodes[0], id, Instant::now() + Duration::from_secs(10)).await?;
    signal(first.0, "-STOP").await?;
    tokio::time::sleep(Duration::from_secs(2)).await;
    signal(first.0, "-CONT").await?;
    // 冻结超过 lease_duration 后租约失效，恢复时实体按 Relocated 停用再激活；无论是否换代，都只能剩当前激活这一条连接。
    let again = ping_until(&nodes[0], id, Instant::now() + Duration::from_secs(10)).await?;
    if again != first {
        wait_old_closed(upstream, id, first, Instant::now(), CLOSE_AFTER_RESUME).await?;
    }
    if open(upstream, id) != vec![again] {
        return Err(format!(
            "N=1 after resume expected only {again:?} open, found {:?}",
            open(upstream, id)
        ));
    }
    signal(first.0, "-KILL").await?;
    nodes[0].forget();
    // 同一墙钟秒内重启的激活 fence 可能不大于前任（RESIDENT.md 第 3.2 节），跨过秒边界再拉起。
    tokio::time::sleep(Duration::from_millis(1100)).await;
    process::respawn(settings, nodes, 0)?;
    super::wait_converged(nodes, 1, Duration::from_secs(20)).await?;
    super::identify(nodes).await?;
    let restarted = ping_until(&nodes[0], id, Instant::now() + Duration::from_secs(10)).await?;
    println!("C1 N=1 before_freeze={first:?} after_resume={again:?} restart={restarted:?}");
    Ok(())
}

/// N=3：SIGSTOP 接管、SIGCONT 收口、SIGKILL 接管。
async fn cluster(nodes: &mut [Node], upstream: &Upstream, id: &str) -> Result<(), String> {
    let mut owner = None;
    for node in nodes.iter() {
        let reply = ping_until(node, id, Instant::now() + Duration::from_secs(10)).await?;
        if owner.is_some_and(|previous| previous != reply) {
            return Err(format!(
                "steady state saw two activations: {owner:?} and {reply:?}"
            ));
        }
        owner = Some(reply);
    }
    let owner = owner.ok_or("no activation observed")?;
    let frozen = node_by_pid(nodes, owner.0)?;
    signal(owner.0, "-STOP").await?;
    let stopped = Instant::now();
    let successor = takeover(nodes, id, frozen, owner.0).await?;
    println!(
        "C1 N=3 sigstop connect_after_signal={}ms successor={successor:?}",
        connected_after(upstream, id, successor, stopped)?
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    signal(owner.0, "-CONT").await?;
    let close = wait_old_closed(upstream, id, owner, Instant::now(), CLOSE_AFTER_RESUME).await?;
    println!("C1 N=3 sigcont close_after_resume={}ms", close.as_millis());
    tokio::time::sleep(Duration::from_secs(1)).await;
    let current = ping_until(&nodes[0], id, Instant::now() + Duration::from_secs(15)).await?;
    let victim = node_by_pid(nodes, current.0)?;
    signal(current.0, "-KILL").await?;
    nodes[victim].forget();
    let killed = Instant::now();
    let after = takeover(nodes, id, victim, current.0).await?;
    wait_old_closed(upstream, id, current, killed, Duration::from_secs(2)).await?;
    println!(
        "C1 N=3 sigkill connect_after_signal={}ms successor={after:?}",
        connected_after(upstream, id, after, killed)?
    );
    Ok(())
}

/// 后继激活连上账号服务的时刻距信号的毫秒数；HTTP 探测的超时与重试不计入。
fn connected_after(
    upstream: &Upstream,
    id: &str,
    activation: (u32, u64),
    signalled: Instant,
) -> Result<u128, String> {
    upstream
        .connections(id)
        .iter()
        .find(|c| (c.pid, c.fence) == activation)
        .map(|c| c.hello.saturating_duration_since(signalled).as_millis())
        .ok_or_else(|| format!("{id}: no connection recorded for {activation:?}"))
}

async fn takeover(
    nodes: &[Node],
    id: &str,
    gone: usize,
    old_pid: u32,
) -> Result<(u32, u64), String> {
    let deadline = Instant::now() + Duration::from_secs(20);
    for (index, node) in nodes
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != gone)
        .cycle()
    {
        let reply = ping_until(node, id, deadline).await?;
        if reply.0 != old_pid {
            return Ok(reply);
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "node {index} still reached pid {old_pid} after it was signalled"
            ));
        }
    }
    unreachable!("cycle over a non-empty node list")
}

fn report(upstream: &Upstream, id: &str, count: usize) -> Result<(), String> {
    let handoffs = upstream.handoffs(id)?;
    for handoff in &handoffs {
        println!(
            "C1 N={count} handoff old={:?} new={:?} stale_beats={} overlap_ms={}",
            handoff.old,
            handoff.new,
            handoff.stale_beats,
            handoff.overlap.map_or("open".to_string(), |overlap| overlap
                .as_millis()
                .to_string())
        );
    }
    let stale: usize = handoffs.iter().map(|handoff| handoff.stale_beats).sum();
    if stale > 0 {
        return Err(format!(
            "N={count}: {stale} heartbeats from a superseded activation arrived after its successor connected"
        ));
    }
    println!(
        "C1 N={count} PASS activations={} handoffs={}",
        upstream.connections(id).len(),
        handoffs.len()
    );
    Ok(())
}
