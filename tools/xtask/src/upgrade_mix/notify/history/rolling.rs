//! 同一个 `HELLO_VERSION` 的两个 revision 之间逐台滚动：裸 subject 的基线节点与 guard 之后的节点同时在线写通知，滚完再改写一次，每条通知只多不少。

use super::support::{SUBJECTS, Sent, backlog, dead_letters};
use crate::rooms_cluster::client::Client;
use crate::upgrade_mix::cluster::{Cluster, DATA, NODES};
use crate::upgrade_mix::notify::inbox;
use crate::upgrade_mix::probes;
use anyhow::{Result, ensure};
use std::time::{Duration, Instant};

const SETTLE: Duration = Duration::from_secs(120);

/// 每个在线节点给每个收件人各写一条，返回其中由基线进程写下的条数。
fn write_all(
    cluster: &Cluster,
    client: &Client,
    sent: &mut Sent,
    base: &str,
    phase: &str,
) -> Result<usize> {
    let mut bare = 0;
    for node in cluster.serving() {
        for subject in SUBJECTS {
            sent.send(
                client,
                node.http,
                subject,
                &format!("{phase}-node-{}-{subject}", node.index),
            )?;
            bare += usize::from(node.image == base);
        }
    }
    Ok(bare)
}

pub fn run(cluster: &mut Cluster, client: &Client, base: &str, next: &str) -> Result<()> {
    // 4c04a53dd 与 b1d88d000 之间 Task 存储的 name 列改了名，同一个 SQLite Task 库不能跨这两个 revision 共用；通知表在业务库里，仍是同一份。
    cluster.override_env(
        next,
        "KXED__TASKS__STORAGE__URL",
        format!("sqlite://{DATA}/tasks-next.sqlite?mode=rwc"),
    );
    for index in 0..NODES {
        cluster.launch(index, base)?;
    }
    probes::converged(client, cluster)?;
    let mut sent = Sent::default();
    let mut bare = write_all(cluster, client, &mut sent, base, "base")?;
    for index in 0..NODES {
        cluster.stop(index)?;
        cluster.launch(index, next)?;
        probes::converged(client, cluster)?;
        let written = write_all(cluster, client, &mut sent, base, &format!("roll-{index}"))?;
        bare += written;
        println!(
            "upgrade-mix notify rolling node={index}: {written} bare rows and {} guard rows written in this step, acknowledged={}",
            NODES * SUBJECTS.len() - written,
            sent.rows.len()
        );
    }
    let deadline = Instant::now() + SETTLE;
    let dead = loop {
        let (pending, dead) = backlog(cluster, next)?;
        if pending == 0 {
            break dead;
        }
        ensure!(
            Instant::now() < deadline,
            "outbox still pending={pending} after the roll"
        );
    };
    let user_dead = dead_letters(cluster, next)?
        .iter()
        .filter(|letter| {
            letter["recipient"]
                .as_str()
                .is_some_and(|who| who.starts_with("user:"))
        })
        .count();
    let port = cluster.nodes[0].http;
    let updated = inbox::convert(cluster, next)?;
    let expected = (bare + user_dead) as u64;
    ensure!(
        updated == expected,
        "recipient update rewrote {updated} rows, expected {expected} (bare inbox rows {bare} + bare dead letters {user_dead})"
    );
    ensure!(
        inbox::convert(cluster, next)? == 0,
        "recipient update rerun was not zero"
    );
    if dead > 0 {
        cluster.once(next, &["notify", "dead", "retry", "--all", "--json"])?;
    }
    let total = sent.expect_inbox(client, port, None)?;
    let (pending, dead) = loop {
        let state = backlog(cluster, next)?;
        if state == (0, 0) || Instant::now() >= deadline {
            break state;
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    ensure!(
        (pending, dead) == (0, 0),
        "outbox pending={pending} dead letters={dead} after the retry"
    );
    println!(
        "upgrade-mix notify rolling: PASS, {total} acknowledged notifications ({bare} written by bare nodes) all readable, recipient update rewrote {updated}, rerun=0, dead letters retried={dead}"
    );
    Ok(())
}
