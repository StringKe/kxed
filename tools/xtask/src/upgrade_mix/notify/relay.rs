use super::super::cluster::Cluster;
use crate::rooms_cluster::client::Client;
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const DELIVERIES: &str = "kxed_notify_deliveries_total";
const PAUSE: Duration = Duration::from_millis(100);

pub fn delivered(text: &str) -> Result<u64> {
    let mut total = 0;
    for line in text.lines() {
        let Some(rest) = line
            .strip_prefix(DELIVERIES)
            .and_then(|rest| rest.strip_prefix('{'))
        else {
            continue;
        };
        let (labels, sample) = rest
            .rsplit_once('}')
            .context("notification metric lacks closing labels")?;
        let labels = labels_map(labels)?;
        if labels.get("channel").map(String::as_str) != Some("push")
            || labels.get("outcome").map(String::as_str) != Some("delivered")
        {
            continue;
        }
        let value: f64 = sample
            .split_whitespace()
            .next()
            .context("notification metric lacks sample")?
            .parse()?;
        ensure!(
            value.is_finite() && value >= 0.0 && value.fract() == 0.0 && value < u64::MAX as f64,
            "invalid notification delivery counter {value}"
        );
        total += value as u64;
    }
    Ok(total)
}

fn labels_map(labels: &str) -> Result<BTreeMap<String, String>> {
    let mut result = BTreeMap::new();
    let mut rest = labels.trim();
    while !rest.is_empty() {
        let (key, value) = rest
            .split_once('=')
            .context("invalid notification metric label")?;
        ensure!(value.starts_with('"'), "metric label is not quoted");
        let mut escaped = false;
        let mut end = None;
        for (index, ch) in value.char_indices().skip(1) {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                end = Some(index + 1);
                break;
            }
        }
        let end = end.context("unterminated metric label")?;
        let decoded: String = serde_json::from_str(&value[..end])?;
        ensure!(
            result.insert(key.trim().to_owned(), decoded).is_none(),
            "duplicate metric label"
        );
        rest = value[end..].trim();
        if !rest.is_empty() {
            rest = rest
                .strip_prefix(',')
                .context("metric labels lack comma")?
                .trim();
        }
    }
    Ok(result)
}

pub fn snapshot(client: &Client, cluster: &Cluster) -> Result<BTreeMap<usize, u64>> {
    cluster
        .running()
        .map(|node| Ok((node.index, delivered(&client.metrics(node.management)?)?)))
        .collect()
}

pub fn increments(
    before: &BTreeMap<usize, u64>,
    after: &BTreeMap<usize, u64>,
) -> Result<Vec<usize>> {
    ensure!(
        before.keys().eq(after.keys()),
        "relay node set changed during notification"
    );
    let mut relays = Vec::new();
    for (&index, &count) in after {
        let previous = before[&index];
        ensure!(
            count >= previous,
            "relay delivery counter reset on node {index}"
        );
        if count > previous {
            relays.push(index);
        }
    }
    Ok(relays)
}

pub fn await_delivery(
    client: &Client,
    cluster: &Cluster,
    before: &BTreeMap<usize, u64>,
    deadline: Instant,
) -> Result<Vec<usize>> {
    loop {
        let relays = increments(before, &snapshot(client, cluster)?)?;
        if !relays.is_empty() {
            return Ok(relays);
        }
        ensure!(
            Instant::now() < deadline,
            "notification received without a push delivered metric increment"
        );
        std::thread::sleep(PAUSE);
    }
}

pub fn pending(value: &Value) -> Result<u64> {
    let rows = value.as_array().context("notify status is not an array")?;
    let mut channels = BTreeMap::new();
    let mut pending = 0;
    for row in rows {
        let channel = row["channel"]
            .as_str()
            .context("notify status lacks channel")?;
        ensure!(
            channels.insert(channel, ()).is_none(),
            "duplicate notify status channel {channel}"
        );
        ensure!(
            row["dead_letters"]
                .as_u64()
                .context("notify status lacks dead_letters")?
                == 0,
            "notify status has dead letters for {channel}"
        );
        pending += row["pending"]
            .as_u64()
            .context("notify status lacks pending")?;
    }
    ensure!(
        channels.contains_key("push"),
        "notify status lacks push channel"
    );
    Ok(pending)
}

pub fn drained(cluster: &Cluster, image: &str, deadline: Instant) -> Result<()> {
    loop {
        let output = cluster.once(image, &["notify", "status", "--json"])?;
        let status: Value = serde_json::from_slice(&output.stdout).context("notify status JSON")?;
        if pending(&status)? == 0 {
            return Ok(());
        }
        ensure!(
            Instant::now() < deadline,
            "notify outbox did not drain: {status}"
        );
        std::thread::sleep(PAUSE);
    }
}
