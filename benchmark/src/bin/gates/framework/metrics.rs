use super::http;
use std::net::SocketAddr;
use std::time::Duration;

pub(super) struct Metrics {
    pub delayed_admitted: u64,
    pub delayed_cancelled: u64,
    pub map_local: u64,
    pub map_remote: u64,
    delayed_due: u64,
    delayed_dropped: u64,
    map_success: u64,
    map_cancelled: u64,
}

pub(super) async fn settled(addr: SocketAddr, timeout: Duration) -> Result<Metrics, String> {
    tokio::time::timeout(timeout, async {
        loop {
            let body = http::get(addr, "/metrics").await?;
            let metrics = parse(&body)?;
            if gauges_are_zero(&body)? {
                return Ok(metrics);
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .map_err(|_| "framework metrics did not settle".to_owned())?
}

fn parse(body: &str) -> Result<Metrics, String> {
    Ok(Metrics {
        delayed_admitted: value(
            body,
            "kxed_task_started_total{mode=\"normal\",trigger=\"after\"}",
        )
        .or_else(|_| value(body, "kxed_map_reduce_started_total"))?,
        delayed_cancelled: value(body, "kxed_task_cancel_total{outcome=\"cancelled\"}").or_else(
            |_| {
                value(
                    body,
                    "kxed_map_reduce_completed_total{outcome=\"cancelled\"}",
                )
            },
        )?,
        delayed_due: value(
            body,
            "kxed_task_terminal_total{mode=\"normal\",status=\"succeeded\"}",
        )
        .or_else(|_| value(body, "kxed_map_reduce_completed_total{outcome=\"success\"}"))?,
        delayed_dropped: value(
            body,
            "kxed_task_reject_total{scope=\"admission\",reason=\"closed\"}",
        )
        .or(Ok::<u64, String>(0))?,
        map_local: value(
            body,
            "kxed_map_reduce_partition_route_total{route=\"local\"}",
        )?,
        map_remote: value(
            body,
            "kxed_map_reduce_partition_route_total{route=\"remote\"}",
        )?,
        map_success: value(body, "kxed_map_reduce_completed_total{outcome=\"success\"}")?,
        map_cancelled: value(
            body,
            "kxed_map_reduce_completed_total{outcome=\"cancelled\"}",
        )?,
    })
}

fn gauges_are_zero(body: &str) -> Result<bool, String> {
    for metric in [
        "kxed_map_reduce_operations",
        "kxed_map_reduce_partitions_inflight",
    ] {
        if value(body, metric)? != 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

fn value(body: &str, selector: &str) -> Result<u64, String> {
    body.lines()
        .find_map(|line| {
            let (name, value) = line.split_once(' ')?;
            (name == selector).then_some(value)
        })
        .ok_or_else(|| format!("metrics omitted {selector}"))?
        .parse::<u64>()
        .map_err(|error| format!("invalid metric {selector}: {error}"))
}

pub(super) fn failures(metrics: &Metrics) -> Vec<String> {
    let mut failures = Vec::new();
    for (actual, expected, name) in [
        (metrics.delayed_admitted, 513, "delayed admitted"),
        (metrics.delayed_cancelled, 512, "delayed cancelled"),
        (metrics.delayed_due, 1, "delayed due"),
        (metrics.map_success, 2, "MapReduce success"),
        (metrics.map_cancelled, 1, "MapReduce cancelled"),
    ] {
        if actual < expected {
            failures.push(format!("framework metric {name} {actual} < {expected}"));
        }
    }
    if metrics.delayed_dropped != 0 {
        failures.push(format!(
            "framework dropped {} delayed Jobs",
            metrics.delayed_dropped
        ));
    }
    if metrics.map_local < 512 || metrics.map_remote != 0 {
        failures.push(format!(
            "MapReduce routes local={} remote={}",
            metrics.map_local, metrics.map_remote
        ));
    }
    failures
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_exact_prometheus_selector() {
        let body = "metric 1\nmetric_total{outcome=\"ok\"} 7\n";
        assert_eq!(value(body, "metric").unwrap(), 1);
        assert_eq!(value(body, "metric_total{outcome=\"ok\"}").unwrap(), 7);
    }
}
