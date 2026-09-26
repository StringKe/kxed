//! R1-R4 四个场景：稳态、owner 冻结、冻结恢复与 owner crash。每个场景都只用
//! HTTP 观察，判定完全落在 [`Ledger`] 上——同一实体的执行者 pid 与 fence 是
//! 「归属唯一」的唯一外部可见证据。

use super::http::{self, Outcome};
use super::ledger::Ledger;
use super::probe;
use super::process::{signal, takeover_window, Node};
use std::time::{Duration, Instant};

pub(super) const ROOM: &str = "room-1";

/// 在 `deadline` 内反复调用直到成功；503 与连接未建立可重试，504/502 与
/// 请求写出后丢失应答记为结果未知。
pub(super) async fn call_until_ok(
    node: &Node,
    ledger: &mut Ledger,
    phase: &str,
    deadline: Instant,
) -> Result<http::CounterReply, String> {
    loop {
        match http::increment(node.http, ROOM).await {
            Outcome::Reply(reply) => {
                ledger.record(phase, reply)?;
                return Ok(reply);
            }
            Outcome::Status(503) | Outcome::Unreachable => {}
            Outcome::Status(504) | Outcome::Status(502) | Outcome::Lost => ledger.unknown(),
            Outcome::Status(other) => {
                return Err(format!(
                    "{phase}: node {} answered HTTP {other}",
                    node.index
                ))
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "{phase}: node {} did not get a reply before the deadline",
                node.index
            ));
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// R1：每个进程各发多轮调用，全部由同一个 pid 执行，计数严格连续。
pub(super) async fn steady_state(nodes: &[Node], ledger: &mut Ledger) -> Result<u32, String> {
    let mut owner = None;
    for _round in 0..5 {
        for node in nodes {
            // 本 harness 的 takeover window 短于探针 TTL，冷激活一律要走一轮
            // release 握手；等待预算按握手往返给，判定仍然只看 pid 与账本。
            let deadline = Instant::now() + takeover_window() * 8;
            let reply = call_until_ok(node, ledger, "R1", deadline).await?;
            match owner {
                None => owner = Some(reply.pid),
                Some(pid) if pid != reply.pid => {
                    return Err(format!(
                        "R1: two executors observed: {pid} and {}",
                        reply.pid
                    ))
                }
                Some(_) => {}
            }
        }
    }
    let owner = owner.ok_or("R1: no owner observed")?;
    println!("R1 owner={owner} calls={}", ledger.calls());
    Ok(owner)
}

pub(super) fn node_by_pid(nodes: &[Node], pid: u32) -> Result<usize, String> {
    nodes
        .iter()
        .position(|node| node.pid() == Some(pid))
        .ok_or_else(|| format!("pid {pid} is not one of the nodes"))
}

/// R2/R3：冻结 owner 后其余进程在接管窗口内接管且计数延续；恢复后旧 owner
/// 必须先回收残留实例，之后无论归属落在谁手里，计数都不能回退。
pub(super) async fn freeze_and_resume(
    nodes: &mut [Node],
    ledger: &mut Ledger,
    owner: u32,
) -> Result<u32, String> {
    let frozen = node_by_pid(nodes, owner)?;
    signal(owner, "-STOP").await?;
    let frozen_at = Instant::now();
    let others: Vec<usize> = (0..nodes.len()).filter(|index| *index != frozen).collect();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut new_owner = None;
    for turn in 0.. {
        let node = &nodes[others[turn % others.len()]];
        let reply = call_until_ok(node, ledger, "R2", deadline).await?;
        if reply.pid == owner {
            return Err("R2: the frozen owner answered a call".into());
        }
        match new_owner {
            None => {
                new_owner = Some(reply.pid);
                println!(
                    "R2 takeover={}ms new_owner={}",
                    frozen_at.elapsed().as_millis(),
                    reply.pid
                );
            }
            Some(pid) if pid != reply.pid => {
                return Err(format!(
                    "R2: two executors after freeze: {pid} and {}",
                    reply.pid
                ))
            }
            Some(_) => {}
        }
        if turn >= 5 {
            break;
        }
    }

    signal(owner, "-CONT").await?;
    let resumed = &nodes[frozen];
    probe::wait_at_least(resumed, probe::LEASE_TEARDOWN, 1.0, Duration::from_secs(15)).await?;
    probe::wait_at_least(resumed, probe::RELOCATED, 1.0, Duration::from_secs(15)).await?;
    let settle = Instant::now() + Duration::from_secs(3);
    let mut executors = std::collections::BTreeSet::new();
    while Instant::now() < settle {
        for node in nodes.iter() {
            let deadline = Instant::now() + Duration::from_secs(15);
            let reply = call_until_ok(node, ledger, "R3", deadline).await?;
            executors.insert(reply.pid);
        }
    }
    let final_owner = call_until_ok(
        &nodes[0],
        ledger,
        "R3",
        Instant::now() + Duration::from_secs(15),
    )
    .await?
    .pid;
    println!(
        "R3 resumed_pid={owner} executors_seen={:?} final_owner={final_owner} calls={}",
        executors,
        ledger.calls()
    );
    Ok(final_owner)
}

/// R4：SIGKILL 当前 owner，其余进程接管且计数延续。返回被杀进程的下标与新
/// owner 的 pid：R8 要用同一个 NodeId 把它重新拉起来。
pub(super) async fn crash(
    nodes: &mut [Node],
    ledger: &mut Ledger,
    owner: u32,
) -> Result<(usize, u32), String> {
    let killed = node_by_pid(nodes, owner)?;
    signal(owner, "-KILL").await?;
    let killed_at = Instant::now();
    nodes[killed].forget();
    let others: Vec<usize> = (0..nodes.len()).filter(|index| *index != killed).collect();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut new_owner = None;
    for turn in 0..6 {
        let node = &nodes[others[turn % others.len()]];
        let reply = call_until_ok(node, ledger, "R4", deadline).await?;
        match new_owner {
            None => {
                new_owner = Some(reply.pid);
                println!(
                    "R4 takeover={}ms new_owner={}",
                    killed_at.elapsed().as_millis(),
                    reply.pid
                );
            }
            Some(pid) if pid != reply.pid => {
                return Err(format!(
                    "R4: two executors after crash: {pid} and {}",
                    reply.pid
                ))
            }
            Some(_) => {}
        }
    }
    let new_owner = new_owner.ok_or("R4: no owner took over after the crash")?;
    Ok((killed, new_owner))
}
