//! R1-R4 四个场景：稳态、owner 冻结、冻结恢复与 owner crash。每个场景都只用
//! HTTP 观察，判定完全落在 [`Ledger`] 上——同一实体的执行者 pid 与 fence 是
//! 「归属唯一」的唯一外部可见证据。

use super::http::{self, Outcome};
use super::ledger::Ledger;
use super::process::{signal, takeover_window, Node};
use std::time::{Duration, Instant};

pub(super) const ROOM: &str = "room-1";

/// 在 `deadline` 内反复调用直到成功；503 是可重试拒绝，504/502 记为结果未知。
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
            Outcome::Status(504) | Outcome::Status(502) => ledger.unknown(),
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

async fn wait_metric(
    node: &Node,
    series: &str,
    at_least: f64,
    timeout: Duration,
) -> Result<f64, String> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(text) = http::metrics(node.http).await {
            if let Some(value) = http::metric(&text, series) {
                if value >= at_least {
                    return Ok(value);
                }
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "node {} never reported {series} >= {at_least}",
                node.index
            ));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// R1：每个进程各发多轮调用，全部由同一个 pid 执行，计数严格连续。
pub(super) async fn steady_state(nodes: &[Node], ledger: &mut Ledger) -> Result<u32, String> {
    let mut owner = None;
    for _round in 0..5 {
        for node in nodes {
            let deadline = Instant::now() + takeover_window() * 4;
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

fn node_by_pid(nodes: &[Node], pid: u32) -> Result<usize, String> {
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
    wait_metric(
        resumed,
        "kxed_placement_lease_teardown_total",
        1.0,
        Duration::from_secs(15),
    )
    .await?;
    wait_metric(
        resumed,
        r#"kxed_resident_deactivate_total{reason="relocated"}"#,
        1.0,
        Duration::from_secs(15),
    )
    .await?;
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

/// R4：SIGKILL 当前 owner，其余进程接管且计数延续。
pub(super) async fn crash(
    nodes: &mut [Node],
    ledger: &mut Ledger,
    owner: u32,
) -> Result<(), String> {
    let killed = node_by_pid(nodes, owner)?;
    signal(owner, "-KILL").await?;
    nodes[killed].forget();
    let killed_at = Instant::now();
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
    Ok(())
}
