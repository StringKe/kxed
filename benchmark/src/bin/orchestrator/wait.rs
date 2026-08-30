use super::process::{write_command, NodeProcess};
use kxed_bench::{epoch_ms, read_control_file, BenchCommand, CommandResult, NodeStatus};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

const FRESH_STATUS: Duration = Duration::from_millis(500);

pub(super) struct Announce {
    pub gossip: std::net::SocketAddr,
}

pub(super) async fn wait_announce(
    node: &mut NodeProcess,
    timeout: Duration,
) -> Result<Announce, String> {
    let started = Instant::now();
    while started.elapsed() <= timeout {
        node.ensure_running()?;
        if let Some(contents) = read_control_file(node.announce()) {
            let mut fields = contents.split_whitespace();
            let _node = fields.next().ok_or_else(|| "announce node".to_string())?;
            let gossip = fields
                .next()
                .ok_or_else(|| "announce gossip".to_string())?
                .parse::<std::net::SocketAddr>()
                .map_err(|error| error.to_string())?;
            let fabric = fields
                .next()
                .ok_or_else(|| "announce fabric".to_string())?
                .parse::<std::net::SocketAddr>()
                .map_err(|error| error.to_string())?;
            if gossip.port() == 0 || fabric.port() == 0 {
                return Err("announce retained port 0".into());
            }
            return Ok(Announce { gossip });
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Err("node announce timeout".into())
}

pub(super) async fn wait_cluster(
    nodes: &mut [NodeProcess],
    expected: usize,
    timeout: Duration,
) -> Result<Vec<NodeStatus>, String> {
    let started = Instant::now();
    let mut last = Vec::new();
    while started.elapsed() <= timeout {
        for node in nodes.iter_mut() {
            node.ensure_running()?;
        }
        last = nodes.iter().filter_map(NodeProcess::status).collect();
        let unique: HashSet<_> = last.iter().map(|status| &status.node).collect();
        if last.len() == nodes.len()
            && unique.len() == nodes.len()
            && last.iter().all(|status| {
                status.fresh(FRESH_STATUS)
                    && status.live == expected
                    && status.sessions == expected - 1
            })
        {
            return Ok(last);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Err(format!(
        "cluster did not converge to live={expected} sessions={}: {last:?}",
        expected - 1
    ))
}

pub(super) async fn wait_sessions(
    nodes: &mut [NodeProcess],
    expected: usize,
    timeout: Duration,
) -> Result<(), String> {
    let started = Instant::now();
    while started.elapsed() <= timeout {
        for node in nodes.iter_mut() {
            node.ensure_running()?;
        }
        let statuses: Vec<_> = nodes.iter().filter_map(NodeProcess::status).collect();
        if statuses.len() == nodes.len()
            && statuses
                .iter()
                .all(|status| status.fresh(FRESH_STATUS) && status.sessions == expected)
        {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Err(format!("sessions did not converge to {expected}"))
}

pub(super) async fn wait_user_routes(
    node: &mut NodeProcess,
    expected: usize,
    timeout: Duration,
) -> Result<NodeStatus, String> {
    let started = Instant::now();
    let mut last = None;
    while started.elapsed() <= timeout {
        node.ensure_running()?;
        last = node.status();
        if let Some(status) = last.as_ref() {
            if status.fresh(FRESH_STATUS) && status.user_routes == expected {
                return Ok(status.clone());
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Err(format!(
        "user routes did not converge to {expected}: {last:?}"
    ))
}

pub(super) async fn wait_user_received(
    node: &mut NodeProcess,
    baseline: u64,
    timeout: Duration,
) -> Result<u64, String> {
    let started = Instant::now();
    let mut last = None;
    while started.elapsed() <= timeout {
        node.ensure_running()?;
        last = node.status();
        if let Some(status) = last.as_ref() {
            if status.fresh(FRESH_STATUS) && status.user_received > baseline {
                return Ok(status.user_received - baseline);
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Err(format!(
        "holder did not observe user push after {baseline}: {last:?}"
    ))
}

pub(super) async fn issue_and_wait(
    nodes: &mut [NodeProcess],
    seq: u64,
    op: &str,
    duration_ms: u64,
) -> Result<Vec<CommandResult>, String> {
    let command = BenchCommand {
        seq,
        op: op.into(),
        start_ms: epoch_ms() + 200,
        duration_ms,
    };
    for node in nodes.iter() {
        write_command(node, &command)?;
    }
    wait_command_results(nodes, seq, op, Duration::from_millis(duration_ms + 2500)).await
}

pub(super) async fn wait_command_results(
    nodes: &mut [NodeProcess],
    seq: u64,
    op: &str,
    deadline: Duration,
) -> Result<Vec<CommandResult>, String> {
    let started = Instant::now();
    let mut last = Vec::new();
    while started.elapsed() <= deadline {
        for node in nodes.iter_mut() {
            node.ensure_running()?;
        }
        let statuses: Vec<_> = nodes.iter().filter_map(NodeProcess::status).collect();
        last = statuses
            .iter()
            .map(|status| status.result.clone())
            .collect();
        if statuses.len() == nodes.len()
            && statuses.iter().all(|status| {
                status.fresh(FRESH_STATUS) && status.result.seq == seq && status.result.op == op
            })
        {
            return Ok(last);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Err(format!(
        "command seq={seq} op={op} did not finish: {last:?}"
    ))
}

pub(super) fn received_snapshot(nodes: &[NodeProcess]) -> Result<HashMap<String, u64>, String> {
    nodes
        .iter()
        .map(|node| {
            let status = node
                .status()
                .filter(|status| status.fresh(FRESH_STATUS))
                .ok_or_else(|| "missing fresh receive baseline".to_string())?;
            Ok((status.node, status.received))
        })
        .collect()
}

pub(super) fn received_delta(
    nodes: &[NodeProcess],
    before: &HashMap<String, u64>,
) -> Result<u64, String> {
    let mut delta = 0u64;
    for node in nodes {
        let status = node
            .status()
            .filter(|status| status.fresh(FRESH_STATUS))
            .ok_or_else(|| "missing fresh receive result".to_string())?;
        let baseline = before
            .get(&status.node)
            .ok_or_else(|| "node identity changed during command".to_string())?;
        delta = delta.saturating_add(status.received.saturating_sub(*baseline));
    }
    Ok(delta)
}
