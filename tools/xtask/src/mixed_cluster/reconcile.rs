use crate::rooms_cluster::client::Client;
use crate::rooms_cluster::spawn::Cluster;
use crate::support::idempotent::{self, Tally, Unconfirmed};
use anyhow::Result;
use std::time::Duration;

const WITHIN: Duration = Duration::from_secs(30);

fn serving(cluster: &Cluster) -> Vec<u16> {
    cluster
        .nodes
        .iter()
        .filter(|node| node.serving())
        .map(|node| node.http)
        .collect()
}

/// 负载里收到 504 的提交在收敛后按原键重提，返回重提接纳的 TaskId，与其他已接纳 Task 一起等成功。
pub fn resubmit(
    client: &Client,
    cluster: &Cluster,
    unconfirmed: &[Unconfirmed],
) -> Result<Vec<String>> {
    let ports = serving(cluster);
    let mut turn = 0;
    unconfirmed
        .iter()
        .map(|entry| {
            idempotent::resubmit(&entry.key, &entry.path, WITHIN, |path, key| {
                let port = ports[turn % ports.len()];
                turn += 1;
                client.post_keyed(port, path, key)
            })
        })
        .collect()
}

/// 重提的 Task 成功之后，候选 id 要么就是它，要么任何进程都查不到。
pub fn resolve(
    client: &Client,
    cluster: &Cluster,
    unconfirmed: &[Unconfirmed],
    resubmitted: &[String],
) -> Result<Tally> {
    let ports = serving(cluster);
    let mut turn = 0;
    let mut tally = Tally::default();
    for (entry, id) in unconfirmed.iter().zip(resubmitted) {
        let settled = idempotent::resolve(&entry.candidate, id, WITHIN, |candidate| {
            let port = ports[turn % ports.len()];
            turn += 1;
            client.lookup(port, candidate)
        })?;
        tally.record(settled);
    }
    Ok(tally)
}
