//! 混跑期间对承接请求的容器做的检查：只经 HTTP 与 `/metrics`，与生产的负载均衡看到的一样。

use super::cluster::{Cluster, NODES, Node};
use super::verdict::Observation;
use crate::rooms_cluster::client::{Client, Scored, series};
use crate::support::idempotent::{self, Keys, Submitted, Tally, Unconfirmed};
use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const SETTLE_WITHIN: Duration = Duration::from_secs(60);
const PAUSE: Duration = Duration::from_millis(200);
const ROOMS: [&str; 3] = ["upgrade-mix-a", "upgrade-mix-b", "upgrade-mix-c"];
const MISMATCH: &str = "kxed_fabric_hello_version_mismatch_total";
const CRON_TICKS: &str = "full_backend_cron_ticks_total";

/// 已接纳的 TaskId 与收到 504 `task_commit_unknown` 的提交；后者恢复后按原键重提再对账。
#[derive(Default)]
pub struct Batch {
    pub accepted: Vec<String>,
    pub unconfirmed: Vec<Unconfirmed>,
}

impl Batch {
    pub fn extend(&mut self, other: Batch) {
        self.accepted.extend(other.accepted);
        self.unconfirmed.extend(other.unconfirmed);
    }
}

fn http_ports(cluster: &Cluster) -> Vec<u16> {
    cluster.serving().map(|node| node.http).collect()
}

/// 指标可能带 label，按名字把各条序列相加；还没有出现的计数按 0。
pub fn metric_sum(text: &str, name: &str) -> f64 {
    text.lines()
        .filter(|line| {
            line.strip_prefix(name)
                .is_some_and(|rest| rest.starts_with(' ') || rest.starts_with('{'))
        })
        .filter_map(|line| line.rsplit(' ').next()?.parse::<f64>().ok())
        .sum()
}

/// 被 Hello 拒绝而排除的容器不在对方的成员视图里，所以期望的成员数是承接请求的容器数，不是 `NODES`。
fn settled(metrics: &str, members: usize) -> bool {
    series(metrics, "kxed_fabric_live_nodes").ok() == Some(members as f64)
        && series(metrics, "kxed_placement_degraded").ok() == Some(0.0)
}

fn joined(client: &Client, node: &Node, members: usize) -> bool {
    client.ready(node.management)
        && client
            .metrics(node.management)
            .is_ok_and(|text| settled(&text, members))
}

pub fn converged(client: &Client, cluster: &Cluster) -> Result<()> {
    let deadline = Instant::now() + SETTLE_WITHIN;
    let members = cluster.serving().count();
    for node in cluster.serving() {
        while !joined(client, node, members) {
            ensure!(
                Instant::now() < deadline,
                "node {} did not become ready with {members} live nodes",
                node.index
            );
            std::thread::sleep(PAUSE);
        }
    }
    Ok(())
}

/// `fresh` 是刚换上 HEAD 的容器；mismatch 只数它自己：两侧在 gossip 层对称互拒，基线 revision 可能还没有这项诊断，被测的 HEAD 必须能报出。
pub fn observe(client: &Client, cluster: &Cluster, fresh: usize) -> Observation {
    let head = &cluster.nodes[fresh];
    let mismatches = client
        .metrics(head.management)
        .map_or(0.0, |text| metric_sum(&text, MISMATCH));
    Observation {
        joined: cluster.serving().all(|node| joined(client, node, NODES)),
        head_ready: client.ready(head.management),
        mismatches: mismatches as u64,
    }
}

pub fn ready(client: &Client, node: &Node) -> bool {
    client.ready(node.management)
}

/// 版本相同的混跑里任何一次 Hello 拒绝都说明 wire 不兼容。
pub fn no_mismatch(client: &Client, cluster: &Cluster) -> Result<()> {
    for node in cluster.serving() {
        let text = client.metrics(node.management)?;
        let rejected = metric_sum(&text, MISMATCH);
        ensure!(
            rejected == 0.0,
            "node {} counted {rejected} Hello version mismatches",
            node.index
        );
    }
    Ok(())
}

pub fn submit(
    client: &Client,
    cluster: &Cluster,
    keys: &Keys,
    count: usize,
    millis: u64,
) -> Result<Batch> {
    let ports = http_ports(cluster);
    ensure!(!ports.is_empty(), "no container is serving");
    let path = format!("/tasks/sleep?ms={millis}");
    let mut batch = Batch::default();
    for turn in 0..count {
        let key = keys.next();
        let (status, body) = client.post_keyed(ports[turn % ports.len()], &path, &key);
        match idempotent::classify(status, &body) {
            Submitted::Accepted(id) => batch.accepted.push(id),
            Submitted::CommitUnknown(candidate) => batch.unconfirmed.push(Unconfirmed {
                key,
                path: path.clone(),
                candidate,
            }),
            Submitted::Unavailable | Submitted::Unreachable => {
                let mut next = turn;
                let id = idempotent::resubmit(&key, &path, SETTLE_WITHIN, |path, key| {
                    next += 1;
                    client.post_keyed(ports[next % ports.len()], path, key)
                })?;
                batch.accepted.push(id);
            }
            Submitted::Other => bail!("POST {path} returned {status:?} {body}"),
        }
    }
    Ok(batch)
}

/// 504 的提交按原键重提，连同已接纳的一起等到 succeeded，再确认候选 id 没有多落一个 Task。
pub fn settle(client: &Client, cluster: &Cluster, batch: Batch) -> Result<(usize, Tally)> {
    let ports = http_ports(cluster);
    let mut turn = 0;
    let mut accepted = batch.accepted;
    let mut resubmitted = Vec::with_capacity(batch.unconfirmed.len());
    for entry in &batch.unconfirmed {
        let id = idempotent::resubmit(&entry.key, &entry.path, SETTLE_WITHIN, |path, key| {
            turn += 1;
            client.post_keyed(ports[turn % ports.len()], path, key)
        })?;
        resubmitted.push(id);
    }
    accepted.extend(resubmitted.iter().cloned());
    tasks_succeeded(client, &ports, &accepted, SETTLE_WITHIN, PAUSE)?;
    let mut tally = Tally::default();
    for (entry, id) in batch.unconfirmed.iter().zip(&resubmitted) {
        let settled = idempotent::resolve(&entry.candidate, id, SETTLE_WITHIN, |candidate| {
            turn += 1;
            client.lookup(ports[turn % ports.len()], candidate)
        })?;
        tally.record(settled);
    }
    Ok((accepted.len(), tally))
}

/// 基线与 HEAD 任一版本写下、另一版本领取的 Task 都必须终止于 succeeded；lost、failed 等终态或超时都判失败。
pub(crate) fn tasks_succeeded(
    client: &Client,
    ports: &[u16],
    ids: &[String],
    timeout: Duration,
    pause: Duration,
) -> Result<()> {
    let deadline = Instant::now() + timeout;
    for (turn, id) in ids.iter().enumerate() {
        let mut attempt = turn;
        loop {
            let port = ports[attempt % ports.len()];
            if let Ok(response) = client.request(port, "GET", &format!("/tasks/{id}"), None) {
                let status: serde_json::Value =
                    serde_json::from_slice(&response.body).unwrap_or_default();
                match (response.status, status["status"].as_str()) {
                    (200, Some("succeeded")) => break,
                    (200, Some("scheduled" | "queued" | "running")) | (503, _) => {}
                    (code, state) => bail!("task {id} on {port}: HTTP {code} status {state:?}"),
                }
            }
            ensure!(
                Instant::now() < deadline,
                "task {id} did not succeed within {}s",
                timeout.as_secs()
            );
            attempt += 1;
            std::thread::sleep(pause);
        }
    }
    Ok(())
}

/// 返回由计划内容派生的 schedule id，任意进程创建都是同一个。
pub fn schedule_cron(client: &Client, cluster: &Cluster) -> Result<String> {
    let port = http_ports(cluster)[0];
    crate::protocol::retry("Cron schedule", SETTLE_WITHIN, || {
        let response = client.request(port, "POST", "/cron/tick", None)?;
        ensure!(
            response.status == 200,
            "cron schedule returned {}",
            response.status
        );
        let body: serde_json::Value = serde_json::from_slice(&response.body)?;
        body["id"]
            .as_str()
            .map(str::to_owned)
            .context("cron schedule reply has no id")
    })
}

/// 速率只作辅助：每秒一次的 Cron 6s 内至少 3 次、至多 8 次；每个 occurrence 只有一个 Task 由业务账本按 occurrence 判定。
/// 被 Hello 拒绝的进程不承接请求，但仍从共享库领 Task 执行，它的计数也要算上。
pub fn cron_ticks(client: &Client, cluster: &Cluster) -> Result<u64> {
    let total = || -> Result<f64> {
        let mut sum = 0.0;
        for node in cluster.running() {
            sum += metric_sum(&client.metrics(node.management)?, CRON_TICKS);
        }
        Ok(sum)
    };
    let before = total()?;
    std::thread::sleep(Duration::from_secs(6));
    let ticks = (total()? - before) as u64;
    ensure!(
        (3..=8).contains(&ticks),
        "Cron fired {ticks} times in 6s across the mixed cluster"
    );
    Ok(ticks)
}

/// 房间调用跨基线与 HEAD 进程路由；每个房间计一分直到收下，`fence` 只增不减（换了激活才变大）。
pub fn rooms(client: &Client, cluster: &Cluster, fences: &mut BTreeMap<String, u64>) -> Result<()> {
    let ports = http_ports(cluster);
    for (turn, room) in ROOMS.iter().enumerate() {
        let port = ports[turn % ports.len()];
        let deadline = Instant::now() + SETTLE_WITHIN;
        while client.score(port, room, 1)? == Scored::Retry {
            ensure!(
                Instant::now() < deadline,
                "room {room} kept answering 503 on {port}"
            );
            std::thread::sleep(PAUSE);
        }
        let snapshot = client
            .snapshot(port, room)?
            .with_context(|| format!("room {room} has no snapshot on {port}"))?;
        let seen = fences.entry((*room).to_owned()).or_insert(snapshot.fence);
        ensure!(
            snapshot.fence >= *seen,
            "room {room} fence went back from {seen} to {}",
            snapshot.fence
        );
        *seen = snapshot.fence;
    }
    Ok(())
}

/// 存储记录解不开（`CorruptRecord`）、另一信封格式的记录与 panic 都写进进程日志。
/// 信封格式不同的整批替换里，停机前一刻 Cron 刚写下的基线信封格式记录会被 HEAD 认出，不算故障。
pub fn no_faults(logs: &[std::path::PathBuf], same_envelope: bool) -> Result<()> {
    for log in logs {
        let text = std::fs::read_to_string(log)?;
        for fault in faults(same_envelope) {
            ensure!(
                !text.contains(fault),
                "{} contains {fault:?}",
                log.display()
            );
        }
    }
    Ok(())
}

fn faults(same_envelope: bool) -> &'static [&'static str] {
    static ALL: [&str; 3] = [
        "panicked",
        "task storage record format is unsupported or corrupt",
        "durable Task record uses another envelope format",
    ];
    if same_envelope { &ALL } else { &ALL[..2] }
}

#[cfg(test)]
mod tests {
    use super::{faults, metric_sum, settled};

    #[test]
    fn the_expected_membership_is_the_serving_containers() {
        let two = "kxed_fabric_live_nodes 2\nkxed_placement_degraded 0\n";
        assert!(
            settled(two, 2),
            "a rejected HEAD node leaves two base members"
        );
        assert!(!settled(two, 3));
        assert!(!settled(
            "kxed_fabric_live_nodes 2\nkxed_placement_degraded 1\n",
            2
        ));
        assert!(!settled("kxed_placement_degraded 0\n", 2));
    }

    #[test]
    fn a_foreign_envelope_format_is_a_fault_only_when_the_formats_match() {
        let foreign = "durable Task record uses another envelope format";
        assert!(faults(true).contains(&foreign));
        assert!(!faults(false).contains(&foreign));
        assert!(faults(false).contains(&"panicked"));
    }

    #[test]
    fn labelled_and_plain_series_are_summed_by_name() {
        let text = "# TYPE kxed_fabric_hello_version_mismatch_total counter\n\
                    kxed_fabric_hello_version_mismatch_total{direction=\"inbound\"} 2\n\
                    kxed_fabric_hello_version_mismatch_total{direction=\"outbound\"} 1\n\
                    kxed_fabric_hello_version_mismatch_total_extra 9\n\
                    full_backend_cron_ticks_total 4\n";
        assert_eq!(
            metric_sum(text, "kxed_fabric_hello_version_mismatch_total"),
            3.0
        );
        assert_eq!(metric_sum(text, "full_backend_cron_ticks_total"), 4.0);
        assert_eq!(metric_sum(text, "kxed_fabric_live_nodes"), 0.0);
    }
}
