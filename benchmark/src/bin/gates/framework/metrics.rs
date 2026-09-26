use super::http;
use std::net::SocketAddr;
use std::time::Duration;

pub(super) struct Metrics {
    pub delayed_started: u64,
    pub cancel_requests: u64,
    pub local_routes: u64,
    pub remote_routes: u64,
    normal_success: u64,
    admission_closed: u64,
    map_success: u64,
    map_started: u64,
    storage_errors: Vec<(&'static str, u64)>,
}

pub(super) async fn settled(addr: SocketAddr, timeout: Duration) -> Result<Metrics, String> {
    tokio::time::timeout(timeout, async {
        loop {
            let body = http::get(addr, "/metrics").await?;
            let metrics = parse(&body)?;
            if gauges_are_zero(&body)? && metrics.map_success == 2 {
                return Ok(metrics);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .map_err(|_| "framework metrics did not settle".to_owned())?
}

fn parse(body: &str) -> Result<Metrics, String> {
    Ok(Metrics {
        delayed_started: value(
            body,
            "kxed_task_started_total{mode=\"normal\",trigger=\"after\"}",
        )?,
        cancel_requests: value(body, "kxed_task_cancel_total{outcome=\"cancelled\"}")?,
        normal_success: value(
            body,
            "kxed_task_terminal_total{mode=\"normal\",status=\"succeeded\"}",
        )?,
        admission_closed: value(
            body,
            "kxed_task_reject_total{scope=\"admission\",reason=\"closed\"}",
        )?,
        local_routes: value(body, "kxed_task_route_total{scope=\"local\"}")?,
        remote_routes: value(body, "kxed_task_route_total{scope=\"remote\"}")?,
        map_success: value(
            body,
            "kxed_task_terminal_total{mode=\"map_reduce\",status=\"succeeded\"}",
        )?,
        map_started: value(
            body,
            "kxed_task_started_total{mode=\"map_reduce\",trigger=\"now\"}",
        )?,
        storage_errors: [
            "claim",
            "renew",
            "checkpoint",
            "finish",
            "inspect",
            "release",
            "prune",
            "cron",
            "graph",
            "cancel",
            "record",
        ]
        .into_iter()
        .map(|operation| {
            value(
                body,
                &format!("kxed_task_storage_errors_total{{operation=\"{operation}\"}}"),
            )
            .map(|count| (operation, count))
        })
        .collect::<Result<Vec<_>, _>>()?,
    })
}

fn gauges_are_zero(body: &str) -> Result<bool, String> {
    for metric in [
        "kxed_task_ready_items",
        "kxed_task_running",
        "kxed_task_roots",
        "kxed_task_children",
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
        (metrics.delayed_started, 1, "delayed started"),
        (
            metrics.cancel_requests,
            514,
            "successful cancellation requests",
        ),
        (metrics.normal_success, 8193, "Normal success"),
        (metrics.map_success, 2, "MapReduce success"),
        (metrics.map_started, 3, "MapReduce started"),
    ] {
        if actual < expected {
            failures.push(format!("framework metric {name} {actual} < {expected}"));
        }
    }
    let storage_errors: Vec<_> = metrics
        .storage_errors
        .iter()
        .filter(|(_, count)| *count != 0)
        .map(|(operation, count)| format!("{operation}={count}"))
        .collect();
    if metrics.admission_closed != 0 || !storage_errors.is_empty() {
        failures.push(format!(
            "framework closed admission {} times and recorded storage errors [{}]",
            metrics.admission_closed,
            storage_errors.join(" ")
        ));
    }
    if metrics.local_routes < 8193 + 512 || metrics.remote_routes != 0 {
        failures.push(format!(
            "Task routes local={} remote={}",
            metrics.local_routes, metrics.remote_routes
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
