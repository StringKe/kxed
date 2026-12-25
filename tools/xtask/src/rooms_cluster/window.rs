use super::client::{Client, Scored, Snapshot, series};
use super::ledger::{Tally, Verdict, bounds, verdict};
use super::spawn::Cluster;
use anyhow::{Result, bail};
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

/// 经存活进程轮流投递：200 记收下，确定未执行的结局换进程重发，结局未知的不重发、只记未知额。
pub fn score_all(
    client: &Client,
    cluster: &Cluster,
    rooms: &[String],
    points: u64,
) -> Result<Tally> {
    let ports: Vec<u16> = cluster
        .nodes
        .iter()
        .filter(|node| node.serving())
        .map(|node| node.http)
        .collect();
    let mut tally = Tally::default();
    for (turn, room) in rooms.iter().enumerate() {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut attempt = turn;
        loop {
            match client.score(ports[attempt % ports.len()], room, points)? {
                Scored::Accepted => tally.accept(room, points),
                Scored::Unknown => tally.unknown(room, points),
                Scored::Retry => {
                    if Instant::now() >= deadline {
                        bail!("{room}: no owner accepted a score within 30s");
                    }
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                }
            }
            break;
        }
    }
    Ok(tally)
}

pub struct Settled {
    pub moved: Vec<String>,
    pub unknown: usize,
}

/// 等全部房间封盘并落账，判定见 `ledger::bounds`：carried 是上一窗口末尾投递的计分。
/// 两份 `Tally` 按值传入，窗口结束即被吸收；轮询中 settled 超过上限立即判重复入账。
pub fn settle(
    client: &Client,
    cluster: &Cluster,
    books: &mut Books,
    rooms: &[String],
    carried: Tally,
    window: Tally,
) -> Result<Settled> {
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
                let expected = bounds(room, previous, now.fence, &carried, &window);
                match verdict(expected, now) {
                    Verdict::Duplicate => bail!(
                        "{room}: settled {} exceeds {expected:?} (fence {}, previous {previous:?})",
                        now.settled,
                        now.fence
                    ),
                    Verdict::Settled => {
                        if !expected.same {
                            moved.push(room.clone());
                        }
                        books.0.insert(room.clone(), now);
                        break;
                    }
                    Verdict::Waiting => {}
                }
                if Instant::now() >= deadline {
                    bail!(
                        "{room}: expected settled {expected:?}, last snapshot {now:?}, previous {previous:?}"
                    );
                }
            } else if Instant::now() >= deadline {
                bail!("{room}: no snapshot before the deadline");
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    Ok(Settled {
        moved,
        unknown: carried.unknown_calls() + window.unknown_calls(),
    })
}

/// 两次快照间隔 1.5s，fence 全部不变才返回：接管与归还结束后再开窗口，窗口内不换激活。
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
            "kxed_task_start_total{mode=\"normal\",trigger=\"now\"}",
        )?;
        counters.push((node.index, failed, started));
    }
    Ok(counters)
}

pub fn active_rooms(client: &Client, port: u16) -> Result<f64> {
    series(&client.metrics(port)?, "kxed_resident_instances")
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
