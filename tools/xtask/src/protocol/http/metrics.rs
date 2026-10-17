use super::{contains, ok, operations};
use crate::protocol::{retry, Options};
use anyhow::{bail, ensure, Result};
use std::time::Duration;

const AUDIT_COUNTER: &str = "full_backend_audit_events_total";

/// `#[on(AuditEvent)]` 缺省订阅只在 emit 所在进程执行，经负载均衡时 `/audit` 未必落到可读指标的那个进程，
/// 所以每轮重发一次，直到该进程的计数超过基线；计数序列在首次投递前不存在，按 0 计。
pub(super) fn check_audit(options: &Options) -> Result<()> {
    let readable = !(options.public_metrics_denied && options.management_port.is_none());
    let baseline = if readable { audit_count(options)? } else { 0.0 };
    retry("Event subscriber delivery", Duration::from_secs(30), || {
        let audit = ok(
            options,
            "POST",
            "/audit",
            Some(br#"{"text":"protocol-smoke"}"#),
        )?;
        ensure!(audit.starts_with(b"accepted"), "unexpected audit response");
        if !readable {
            return Ok(());
        }
        let count = audit_count(options)?;
        ensure!(
            count > baseline,
            "{AUDIT_COUNTER} stayed at {count}, baseline {baseline}"
        );
        Ok(())
    })
}

fn audit_count(options: &Options) -> Result<f64> {
    let response = operations(options, "/metrics")?;
    ensure!(
        response.status == 200,
        "metrics returned {}",
        response.status
    );
    Ok(optional_metric(&response.body, AUDIT_COUNTER)?.unwrap_or(0.0))
}

pub(super) fn check_metrics(options: &Options) -> Result<()> {
    let response = operations(options, "/metrics")?;
    if options.public_metrics_denied && options.management_port.is_none() {
        ensure!(
            matches!(response.status, 403 | 404),
            "public metrics returned {}",
            response.status
        );
        return Ok(());
    }
    ensure!(
        response.status == 200,
        "metrics returned {}",
        response.status
    );
    for metric in [
        "kxed_ready 1",
        "kxed_connection_registry_entries",
        "kxed_fabric_sessions",
        "kxed_fabric_live_nodes",
        "kxed_presence_uids",
        "kxed_task_start_total",
        "kxed_task_terminal_total",
        "kxed_task_ready_items",
    ] {
        ensure!(
            contains(&response.body, metric.as_bytes()),
            "metrics omitted {metric}"
        );
    }
    if options.public_only {
        ensure!(
            contains(&response.body, b"kxed_ready 1\n"),
            "public-only process is not ready"
        );
    }
    Ok(())
}

pub fn check_cron(options: &Options) -> Result<()> {
    retry("Cron fire", Duration::from_secs(35), || {
        let response = operations(options, "/metrics")?;
        ensure!(
            response.status == 200,
            "metrics returned {}",
            response.status
        );
        let metrics = response.body;
        let accepted = metric_value(
            &metrics,
            "kxed_task_cron_occurrence_total{outcome=\"accepted\"}",
        )?;
        let started = metric_value(
            &metrics,
            "kxed_task_start_total{mode=\"normal\",trigger=\"cron\"}",
        )?;
        ensure!(
            accepted > 0.0 && started > 0.0,
            "Cron accepted {accepted} occurrences and started {started} Tasks"
        );
        Ok(())
    })
}

fn metric_value(payload: &[u8], name: &str) -> Result<f64> {
    match optional_metric(payload, name)? {
        Some(value) => Ok(value),
        None => bail!("metric {name} is absent"),
    }
}

fn optional_metric(payload: &[u8], name: &str) -> Result<Option<f64>> {
    let payload = std::str::from_utf8(payload)?;
    let prefix = format!("{name} ");
    for line in payload.lines() {
        if let Some(value) = line.strip_prefix(&prefix) {
            return Ok(Some(value.trim().parse()?));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_absent_counter_reads_as_none_and_a_present_one_as_its_value() {
        let delivered = b"full_backend_audit_events_total 3\n";
        let count = optional_metric(delivered, AUDIT_COUNTER).unwrap();
        assert_eq!(count.map(|count| count as u64), Some(3));
        let ready = b"kxed_ready 1\n";
        assert!(optional_metric(ready, AUDIT_COUNTER).unwrap().is_none());
        assert!(metric_value(ready, AUDIT_COUNTER).is_err());
        assert_eq!(metric_value(ready, "kxed_ready").unwrap() as u64, 1);
    }
}
