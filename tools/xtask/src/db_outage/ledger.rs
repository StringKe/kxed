//! Cron 与 durable Event 的恢复判据。full-backend 的业务账本里，每秒 tick 按 TaskId 一行、两个 durable 订阅者按投递键各一行：
//! 恢复后 Cron 接纳计数与账本行数都要增长且每个 occurrence 只有一个 Task；故障中带 key 的发布只得到有界的 503 或 504，
//! 按原 key 重发后每个订阅者恰好一行。

use super::bounds;
use super::client::Probe;
use super::run::{Run, BASELINE_READY, POLL};
use anyhow::{anyhow, bail, ensure, Context, Result};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// 恢复后的增长期限：tick 每秒到期，Cron 扫描在恢复后的下一轮就接纳新 occurrence，留出多轮扫描与租约接手的余量。
const CRON_GROWTH: Duration = Duration::from_secs(45);
const ACCEPTED: &str = "kxed_task_cron_occurrence_total{outcome=\"accepted\"}";
const SUBSCRIBERS: [&str; 2] = ["ledger", "archive"];

/// 跨故障延续的账本状态：tick 计划 id 与已发出过的 audit key。
#[derive(Default)]
pub struct Ledger {
    schedule: String,
    keys: Vec<String>,
}

pub struct CronMark {
    accepted: f64,
    runs: usize,
}

impl Run<'_> {
    /// 计划 id 由内容派生，任意进程创建都得到同一个；刚就绪时可能短暂 503，在启动期限内重试。
    pub fn start_ticks(&mut self, within: Duration) -> Result<()> {
        let port = self.ports()[0].1;
        let since = Instant::now();
        loop {
            let probe = self.client.post(port, "/cron/tick");
            if let (Some(200), Some(id)) = (probe.status, probe.body["id"].as_str()) {
                self.ledger.schedule = id.to_owned();
                return Ok(());
            }
            ensure!(
                since.elapsed() <= within,
                "POST /cron/tick: {}",
                probe.describe()
            );
            std::thread::sleep(POLL);
        }
    }

    /// 故障前的发布必须成功，它在恢复后与故障中的发布一起核对账本；限流后端偶发的 503 与 `submit_batch` 一样按原 key 重发。
    pub fn emit_before(&mut self) -> Result<CronMark> {
        let key = self.keys.next();
        let port = self.ports()[0].1;
        crate::protocol::retry("audit emit before the outage", BASELINE_READY, || {
            let probe = self.client.emit_audit(port, &key);
            ensure!(probe.status == Some(200), "{}", probe.describe());
            Ok(())
        })?;
        self.ledger.keys.push(key);
        // 负载下存储读取可能短暂 503，与上面的发布一样在就绪期限内重读。
        let runs = crate::protocol::retry(
            "Cron runs ledger before the outage",
            BASELINE_READY,
            || {
                self.cron_runs()?
                    .context("GET /cron/{id}/runs did not return 200")
            },
        )?;
        Ok(CronMark {
            accepted: 0.0,
            runs: runs.len(),
        })
    }

    /// 每个进程同时发一次带新 key 的发布：Task 存储或共享限流不可用时只能是上限内的 503 或 504，504 的结局由恢复后按原 key 重发收敛。
    pub fn emit_during(&mut self, scene: &str) -> Result<()> {
        let client = &self.client;
        let keyed: Vec<(usize, u16, String)> = self
            .ports()
            .into_iter()
            .map(|(node, port)| (node, port, self.keys.next()))
            .collect();
        let outcomes: Vec<(usize, String, Probe)> = std::thread::scope(|scope| {
            let handles: Vec<_> = keyed
                .iter()
                .map(|(node, port, key)| {
                    (
                        *node,
                        key.clone(),
                        scope.spawn(move || client.emit_audit(*port, key)),
                    )
                })
                .collect();
            handles
                .into_iter()
                .map(|(node, key, handle)| {
                    Ok((
                        node,
                        key,
                        handle.join().map_err(|_| anyhow!("emit thread panicked"))?,
                    ))
                })
                .collect::<Result<_>>()
        })?;
        for (node, key, probe) in outcomes {
            let bounded =
                matches!(probe.status, Some(503 | 504)) && probe.elapsed <= bounds::request();
            ensure!(
                bounded,
                "{scene}: audit emit on node {node} while the store is down: {}",
                probe.describe()
            );
            self.ledger.keys.push(key);
        }
        Ok(())
    }

    pub fn cron_accepted(&self) -> Result<f64> {
        let mut total = 0.0;
        for (_, port) in self.ports() {
            total += counter(&self.client.metrics(port)?, ACCEPTED)?;
        }
        Ok(total)
    }

    pub fn mark_restored(&self, mut mark: CronMark) -> Result<CronMark> {
        mark.accepted = self.cron_accepted()?;
        Ok(mark)
    }

    /// 从恢复完成算起：接纳计数超过数据源恢复时的值、账本行数超过故障前，且没有一个 occurrence 出现两个 Task。
    pub fn cron_recovered(&self, mark: &CronMark) -> Result<String> {
        let since = Instant::now();
        loop {
            let accepted = self.cron_accepted()?;
            let runs = self.cron_runs()?.unwrap_or_default();
            if accepted > mark.accepted && runs.len() > mark.runs {
                return Ok(format!(
                    "cron_accepted={accepted} (restored at {}) cron_runs={} (before {})",
                    mark.accepted,
                    runs.len(),
                    mark.runs
                ));
            }
            ensure!(
                since.elapsed() <= CRON_GROWTH,
                "Cron did not resume within {}s: accepted {accepted} vs {} at restore, {} runs vs {} before the outage",
                CRON_GROWTH.as_secs(),
                mark.accepted,
                runs.len(),
                mark.runs
            );
            std::thread::sleep(POLL);
        }
    }

    /// 每个 occurrence 只能对应一个 TaskId；账本按 TaskId 去重，同一 occurrence 两行就是重复接纳。读不到账本时返回 `None`。
    fn cron_runs(&self) -> Result<Option<Vec<String>>> {
        let path = format!("/cron/{}/runs", self.ledger.schedule);
        let probe = self.client.get(self.ports()[0].1, &path);
        if probe.status != Some(200) {
            return Ok(None);
        }
        let runs = probe.body["runs"]
            .as_array()
            .with_context(|| format!("GET {path}: {}", probe.body))?;
        let mut tasks: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for run in runs {
            let occurrence = run["occurrence"]
                .as_str()
                .context("run without occurrence")?;
            let task = run["task_id"].as_str().context("run without task_id")?;
            tasks.entry(occurrence).or_default().push(task);
        }
        if let Some((occurrence, ids)) = tasks.iter().find(|(_, ids)| ids.len() > 1) {
            bail!(
                "Cron occurrence {occurrence} was admitted as {} Tasks: {ids:?}",
                ids.len()
            );
        }
        Ok(Some(
            tasks
                .keys()
                .map(|occurrence| (*occurrence).to_owned())
                .collect(),
        ))
    }

    /// 每个 key 按原样重发到 200，再等两个 durable 订阅者各恰好一行；任何一行以上都是同一投递被接纳了两次。
    pub fn audit_settled(&self, resend: Duration, settle: Duration) -> Result<String> {
        let ports = self.ports();
        let since = Instant::now();
        let mut turn = 0;
        for key in &self.ledger.keys {
            loop {
                let probe = self.client.emit_audit(ports[turn % ports.len()].1, key);
                turn += 1;
                if probe.status == Some(200) {
                    break;
                }
                ensure!(
                    since.elapsed() <= resend,
                    "resending audit {key}: {}",
                    probe.describe()
                );
                std::thread::sleep(POLL);
            }
        }
        let since = Instant::now();
        let mut pending: Vec<&String> = self.ledger.keys.iter().collect();
        while !pending.is_empty() {
            let mut waiting = Vec::new();
            for key in pending {
                let probe = self
                    .client
                    .get(ports[turn % ports.len()].1, &format!("/audit/{key}"));
                turn += 1;
                if !delivered_once(key, &probe)? {
                    waiting.push(key);
                }
            }
            pending = waiting;
            if !pending.is_empty() {
                ensure!(
                    since.elapsed() <= settle,
                    "audit deliveries not recorded within {}ms: {pending:?}",
                    settle.as_millis()
                );
                std::thread::sleep(POLL);
            }
        }
        Ok(format!("audit_keys={}", self.ledger.keys.len()))
    }
}

/// 读不到账本（业务库尚未恢复）时继续等；读到超过一行立即失败。
fn delivered_once(key: &str, probe: &Probe) -> Result<bool> {
    if probe.status != Some(200) {
        return Ok(false);
    }
    let mut complete = true;
    for subscriber in SUBSCRIBERS {
        let rows = probe.body[subscriber]
            .as_u64()
            .with_context(|| format!("audit {key}: {}", probe.body))?;
        ensure!(
            rows <= 1,
            "audit {key} reached {subscriber} as {rows} separate deliveries: {}",
            probe.body
        );
        complete &= rows == 1;
    }
    Ok(complete)
}

/// 没有接纳过的进程可能还没导出这条序列，按 0 计。
fn counter(text: &str, name: &str) -> Result<f64> {
    let prefix = format!("{name} ");
    match text.lines().find_map(|line| line.strip_prefix(&prefix)) {
        Some(value) => value
            .trim()
            .parse()
            .map_err(|error| anyhow!("{name}: {error}")),
        None => Ok(0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::{counter, delivered_once};
    use crate::db_outage::client::Probe;
    use serde_json::json;
    use std::time::Duration;

    fn probe(status: u16, body: serde_json::Value) -> Probe {
        Probe {
            status: Some(status),
            elapsed: Duration::ZERO,
            body,
        }
    }

    #[test]
    fn a_second_delivery_row_fails_and_a_missing_one_keeps_waiting() {
        assert!(delivered_once("k", &probe(200, json!({"ledger": 1, "archive": 1}))).unwrap());
        assert!(!delivered_once("k", &probe(200, json!({"ledger": 1, "archive": 0}))).unwrap());
        assert!(!delivered_once("k", &probe(503, json!("unavailable"))).unwrap());
        assert!(delivered_once("k", &probe(200, json!({"ledger": 2, "archive": 1}))).is_err());
    }

    #[test]
    fn an_absent_counter_reads_as_zero() {
        let text = "kxed_task_cron_occurrence_total{outcome=\"accepted\"} 4\n";
        assert_eq!(counter(text, super::ACCEPTED).unwrap(), 4.0);
        assert_eq!(counter("", super::ACCEPTED).unwrap(), 0.0);
    }
}
