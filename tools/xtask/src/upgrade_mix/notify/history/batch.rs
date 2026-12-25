//! 裸 subject 的基线集群整批换成 HEAD：基线进程写下的站内信与 outbox 行必须经 `notify recipient update` 与 `notify dead retry` 无损、不重复地交给 HEAD。

use super::support::{SUBJECTS, Sent, backlog, dead_letters};
use crate::protocol::ws_client::WsClient;
use crate::rooms_cluster::client::Client;
use crate::support::jwt::Signer;
use crate::upgrade_mix::cluster::{Cluster, DATA, NODES};
use crate::upgrade_mix::notify::{guard, inbox};
use crate::upgrade_mix::probes;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const SETTLE: Duration = Duration::from_secs(120);
const QUIET: Duration = Duration::from_secs(3);
const ROUNDS: usize = 4;
const BACKLOG_ROWS: usize = 8;

pub fn run(
    cluster: &mut Cluster,
    client: &Client,
    signer: &Signer,
    base: &str,
    head: &str,
) -> Result<()> {
    // Task 存储的 name 列在基线之后改过名，HEAD 用自己的 Task 库，通知表仍在共用的业务库里。
    cluster.override_env(
        head,
        "KXED__TASKS__STORAGE__URL",
        format!("sqlite://{DATA}/tasks-head.sqlite?mode=rwc"),
    );
    for index in 0..NODES {
        cluster.launch(index, base)?;
    }
    probes::converged(client, cluster)?;
    let mut sent = Sent::default();
    for round in 0..ROUNDS {
        for (node, entry) in cluster.nodes.iter().enumerate().take(NODES) {
            for subject in SUBJECTS {
                let port = entry.http;
                sent.send(
                    client,
                    port,
                    subject,
                    &format!("base-round-{round}-node-{node}-{subject}"),
                )?;
            }
        }
    }
    let delivered = sent.rows.len();
    println!(
        "upgrade-mix notify batch: base wrote {delivered} acknowledged notifications on three bare-subject nodes"
    );
    let token = signer.user(SUBJECTS[0])?;
    kill_with_backlog(cluster, client, &token, &mut sent)?;
    let (pending, dead) = backlog(cluster, base)?;
    ensure!(
        pending > 0,
        "the base cluster left no pending outbox rows to migrate"
    );
    println!(
        "upgrade-mix notify batch: base stopped with {} notifications, outbox pending={pending}, dead letters={dead}",
        sent.rows.len()
    );
    for index in 0..NODES {
        cluster.launch(index, head)?;
    }
    probes::converged(client, cluster)?;
    let port = cluster.nodes[0].http;
    for subject in SUBJECTS {
        let seen = inbox::read(client, port, subject)?;
        ensure!(
            seen.is_empty(),
            "HEAD read {} bare-subject rows of {subject} before conversion",
            seen.len()
        );
    }
    let quarantined = wait_quarantined(cluster, head, dead + pending)?;
    for letter in &quarantined {
        let reason = letter["reason"].as_str().context("dead letter reason")?;
        ensure!(
            reason.contains("notify recipient update"),
            "dead letter reason does not name the remedy: {reason}"
        );
    }
    let updated = inbox::convert(cluster, head)?;
    let expected = sent.rows.len() as u64 + quarantined.len() as u64;
    ensure!(
        updated == expected,
        "recipient update rewrote {updated} rows, expected {expected} (inbox {} + dead letters {})",
        sent.rows.len(),
        quarantined.len()
    );
    ensure!(
        inbox::convert(cluster, head)? == 0,
        "recipient update rerun was not zero"
    );
    let total = sent.expect_inbox(client, port, None)?;
    println!(
        "upgrade-mix notify batch: recipient update rewrote {updated} rows (inbox {total}, dead letters {}), rerun=0, HEAD inbox equals the {total} acknowledged ids and bodies",
        quarantined.len()
    );
    retry_once(cluster, client, signer, head, &quarantined)
}

/// S0 的连接登记在节点 2 上，节点 2 被 SIGKILL 后其余节点的 relay 投递失败，按退避重试；趁行还在 outbox 里把剩下的节点也 SIGKILL，留在库里的就是基线二进制真实写下的未送达行。
fn kill_with_backlog(
    cluster: &mut Cluster,
    client: &Client,
    token: &str,
    sent: &mut Sent,
) -> Result<()> {
    let deadline = Instant::now() + SETTLE;
    let socket = guard::connect(cluster.nodes[2].http, token, deadline)?;
    cluster.kill(2)?;
    drop(socket);
    for row in 0..BACKLOG_ROWS {
        let port = cluster.nodes[row % 2].http;
        sent.send(client, port, SUBJECTS[0], &format!("backlog-{row}"))?;
    }
    cluster.kill_all()
}

fn wait_quarantined(cluster: &Cluster, head: &str, expected: u64) -> Result<Vec<Value>> {
    let deadline = Instant::now() + SETTLE;
    loop {
        let (pending, dead) = backlog(cluster, head)?;
        if pending == 0 && dead == expected {
            return dead_letters(cluster, head);
        }
        ensure!(
            Instant::now() < deadline,
            "HEAD relay left pending={pending} dead={dead}, expected pending=0 dead={expected}"
        );
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// 每个收件人在线时重试死信：每条通知恰好推一次，之后 outbox 与死信都清空。
fn retry_once(
    cluster: &Cluster,
    client: &Client,
    signer: &Signer,
    head: &str,
    letters: &[Value],
) -> Result<()> {
    let _ = client;
    let mut sockets = Vec::new();
    for subject in SUBJECTS {
        let deadline = Instant::now() + SETTLE;
        sockets.push(guard::connect(
            cluster.nodes[0].http,
            &signer.user(subject)?,
            deadline,
        )?);
    }
    let output = cluster.once(head, &["notify", "dead", "retry", "--all", "--json"])?;
    let retried: Value = serde_json::from_slice(&output.stdout)?;
    println!("upgrade-mix notify batch: dead retry {retried}");
    let wanted: BTreeMap<String, usize> = letters
        .iter()
        .map(|letter| {
            Ok((
                letter["notification"]
                    .as_str()
                    .context("dead letter notification")?
                    .to_owned(),
                0,
            ))
        })
        .collect::<Result<_>>()?;
    let mut counts = wanted.clone();
    let deadline = Instant::now() + SETTLE;
    while counts.values().any(|seen| *seen == 0) {
        for socket in &mut sockets {
            collect(socket, &mut counts, Duration::from_millis(200))?;
        }
        ensure!(
            Instant::now() < deadline,
            "retried notifications never reached their recipients: {counts:?}"
        );
    }
    let quiet_until = Instant::now() + QUIET;
    while Instant::now() < quiet_until {
        for socket in &mut sockets {
            collect(socket, &mut counts, Duration::from_millis(200))?;
        }
    }
    ensure!(
        counts.values().all(|seen| *seen == 1),
        "a retried notification was pushed other than exactly once: {counts:?}"
    );
    let settled = Instant::now() + SETTLE;
    loop {
        if backlog(cluster, head)? == (0, 0) {
            break;
        }
        ensure!(
            Instant::now() < settled,
            "outbox or dead letters did not clear after the retry"
        );
        std::thread::sleep(Duration::from_millis(500));
    }
    println!(
        "upgrade-mix notify batch: PASS, {} retried notifications pushed exactly once, pending=0 dead letters=0",
        counts.len()
    );
    Ok(())
}

fn collect(
    socket: &mut WsClient,
    counts: &mut BTreeMap<String, usize>,
    wait: Duration,
) -> Result<()> {
    socket.set_read_timeout(wait)?;
    let Ok(frame) = socket.recv() else {
        return Ok(());
    };
    let frame: Value = serde_json::from_slice(frame.bytes())?;
    if frame["kind"] != "kxed.notification" {
        return Ok(());
    }
    let id = frame["body"]["id"]
        .as_str()
        .context("notification frame id")?;
    if let Some(seen) = counts.get_mut(id) {
        *seen += 1;
    }
    Ok(())
}
