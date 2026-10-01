use super::verdict::{self, Frozen};
use crate::rooms_cluster::client::{series, Client};
use crate::rooms_cluster::spawn::Cluster;
use crate::support::idempotent::{Keys, Unconfirmed};
use anyhow::{anyhow, Context, Result};
use std::time::{Duration, Instant};

/// 冻结期间被拒绝的提交，解冻后按键对账。
#[derive(Default)]
pub struct Outcomes {
    /// 503 的键：确定没有写入。
    pub rejected: Vec<String>,
    pub unconfirmed: Vec<Unconfirmed>,
}

/// 每个进程一条线程，带新键提交、读 `/healthz` 与存活成员数；全部结束后才解冻，
/// 串行探测会让后面的请求落在解冻之后。
pub fn frozen_round(
    client: &Client,
    cluster: &Cluster,
    keys: &Keys,
    path: &str,
    bound: Duration,
    outcomes: &mut Outcomes,
) -> Result<()> {
    let expected = cluster.nodes.len();
    let nodes: Vec<(usize, u16)> = cluster
        .nodes
        .iter()
        .map(|node| (node.index, node.http))
        .collect();
    let observed = std::thread::scope(|scope| {
        let handles: Vec<_> = nodes
            .iter()
            .map(|&(node, port)| {
                let key = keys.next();
                scope.spawn(move || observe(client, node, port, key, path, bound, expected))
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .map_err(|_| anyhow!("probe thread panicked"))
                    .and_then(|outcome| outcome)
            })
            .collect::<Result<Vec<_>>>()
    })?;
    for (key, frozen) in observed {
        match frozen {
            Frozen::Rejected => outcomes.rejected.push(key),
            Frozen::Unconfirmed(candidate) => outcomes.unconfirmed.push(Unconfirmed {
                key,
                path: path.to_owned(),
                candidate,
            }),
        }
    }
    Ok(())
}

fn observe(
    client: &Client,
    node: usize,
    port: u16,
    key: String,
    path: &str,
    bound: Duration,
    expected: usize,
) -> Result<(String, Frozen)> {
    let started = Instant::now();
    let (status, body) = client.post_keyed(port, path, &key);
    let frozen = verdict::frozen_submit(status, started.elapsed(), &body, bound)
        .with_context(|| format!("node {node}"))?;
    let health = client
        .request(port, "GET", "/healthz", None)
        .ok()
        .map(|response| response.status);
    verdict::healthy(node, health)?;
    let metrics = client
        .metrics(port)
        .with_context(|| format!("node {node} /metrics while the disk was frozen"))?;
    verdict::live_nodes_held(node, series(&metrics, "kxed_fabric_live_nodes")?, expected)?;
    Ok((key, frozen))
}
