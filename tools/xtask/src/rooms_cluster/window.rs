use super::client::{series, Client, Snapshot};
use super::spawn::Cluster;
use anyhow::{bail, Result};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// 每个房间最近一次确认的激活与已落账金额。房间状态只在内存里，fence 变了就是新激活、账本从 0 开始。
#[derive(Default)]
pub struct Books(BTreeMap<String, Snapshot>);

pub fn rooms(prefix: &str, count: usize) -> Vec<String> {
    (0..count)
        .map(|index| format!("{prefix}-{index}"))
        .collect()
}

/// 经存活进程轮流投递，直到房间确认收下；只计 200，没收到确认的计分不入期望。
pub fn score_all(client: &Client, cluster: &Cluster, rooms: &[String], points: u64) -> Result<()> {
    let ports: Vec<u16> = cluster
        .nodes
        .iter()
        .filter(|node| node.serving())
        .map(|node| node.http)
        .collect();
    for (turn, room) in rooms.iter().enumerate() {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut attempt = turn;
        while !client.score(ports[attempt % ports.len()], room, points)? {
            if Instant::now() >= deadline {
                bail!("{room}: no owner accepted a score within 30s");
            }
            attempt += 1;
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(())
}

/// 等全部房间封盘并落账。同一激活上期望 `上次 settled + carried + points`，换了激活期望 `points`：
/// carried 是上一窗口末尾投递、只会留在原激活里的计分。轮询中 settled 超过期望立即判失败，即重复入账。
pub fn settle(
    client: &Client,
    cluster: &Cluster,
    books: &mut Books,
    rooms: &[String],
    carried: u64,
    points: u64,
) -> Result<Vec<String>> {
    let port = cluster
        .nodes
        .iter()
        .find(|node| node.serving())
        .map(|node| node.http)
        .expect("at least one node runs");
    let deadline = Instant::now() + Duration::from_secs(45);
    let mut moved = Vec::new();
    for room in rooms {
        let previous = books.0.get(room).copied();
        loop {
            if let Some(now) = client.snapshot(port, room)? {
                let same = previous.is_some_and(|previous| previous.fence == now.fence);
                let expected = if same {
                    previous.map_or(0, |previous| previous.settled) + carried + points
                } else {
                    points
                };
                if now.settled > expected {
                    bail!(
                        "{room}: settled {} exceeds {expected} (fence {}, previous {previous:?})",
                        now.settled,
                        now.fence
                    );
                }
                if now.pending == 0 && now.settled == expected {
                    if !same {
                        moved.push(room.clone());
                    }
                    books.0.insert(room.clone(), now);
                    break;
                }
                if Instant::now() >= deadline {
                    bail!("{room}: expected settled {expected}, last snapshot {now:?}, previous {previous:?}");
                }
            } else if Instant::now() >= deadline {
                bail!("{room}: no snapshot before the deadline");
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    Ok(moved)
}

/// 两次快照间隔 1.5s，fence 全部不变才返回：接管与归还结束后再开窗口，窗口内不再换激活。
pub fn wait_stable(
    client: &Client,
    cluster: &Cluster,
    books: &mut Books,
    rooms: &[String],
) -> Result<()> {
    let port = cluster
        .nodes
        .iter()
        .find(|node| node.serving())
        .map(|node| node.http)
        .expect("at least one node runs");
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let first = snapshots(client, port, rooms)?;
        std::thread::sleep(Duration::from_millis(1500));
        let second = snapshots(client, port, rooms)?;
        if first.is_some() && first == second {
            for (room, snapshot) in rooms.iter().zip(second.unwrap_or_default()) {
                let known = books
                    .0
                    .get(room)
                    .is_some_and(|previous| previous.fence == snapshot.fence);
                if !known || snapshot.pending == 0 {
                    books.0.insert(room.clone(), snapshot);
                }
            }
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!("room activations did not settle within 60s");
        }
    }
}

fn snapshots(client: &Client, port: u16, rooms: &[String]) -> Result<Option<Vec<Snapshot>>> {
    let mut all = Vec::with_capacity(rooms.len());
    for room in rooms {
        match client.snapshot(port, room)? {
            Some(snapshot) if snapshot.pending == 0 => all.push(snapshot),
            _ => return Ok(None),
        }
    }
    Ok(Some(all))
}

const REMOTE_FAILURES: [&str; 5] = [
    "fallback",
    "indeterminate",
    "panic",
    "no_executor",
    "affinity_unavailable",
];

/// 每个存活进程的计数：没有在亲和目标上执行成功的远端投递，与本机提交的 Normal Task。
pub fn task_counters(client: &Client, cluster: &Cluster) -> Result<Vec<(usize, f64, f64)>> {
    let mut counters = Vec::new();
    for node in cluster.nodes.iter().filter(|node| node.serving()) {
        let text = client.metrics(node.http)?;
        let mut failed = 0.0;
        for outcome in REMOTE_FAILURES {
            failed += series(
                &text,
                &format!("kxed_task_remote_execute_total{{outcome=\"{outcome}\"}}"),
            )?;
        }
        let started = series(
            &text,
            "kxed_task_started_total{mode=\"normal\",trigger=\"now\"}",
        )?;
        counters.push((node.index, failed, started));
    }
    Ok(counters)
}

pub fn active_rooms(client: &Client, port: u16) -> Result<f64> {
    series(&client.metrics(port)?, "kxed_resident_active")
}

/// 等全部在线进程的 `kxed_placement_takeover_settled` 变为 1，返回等待途中是否有进程报过 0。
pub fn wait_takeover_settled(client: &Client, cluster: &Cluster) -> Result<bool> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut held = false;
    for node in cluster.nodes.iter().filter(|node| node.serving()) {
        while series(
            &client.metrics(node.http)?,
            "kxed_placement_takeover_settled",
        )? != 1.0
        {
            held = true;
            if Instant::now() >= deadline {
                bail!("node {} kept the takeover gate closed", node.index);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(held)
}

pub fn wait_converged(client: &Client, cluster: &Cluster, live: usize) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(30);
    for node in cluster.nodes.iter().filter(|node| node.serving()) {
        loop {
            let converged = client.ready(node.http)
                && client.metrics(node.http).is_ok_and(|text| {
                    series(&text, "kxed_fabric_live_nodes").ok() == Some(live as f64)
                        && series(&text, "kxed_placement_degraded").ok() == Some(0.0)
                });
            if converged {
                break;
            }
            if Instant::now() >= deadline {
                bail!("node {} did not converge to {live} live nodes", node.index);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(())
}
