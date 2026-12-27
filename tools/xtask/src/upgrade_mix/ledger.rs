//! full-backend 业务账本上的混跑判据，账本是共享 volume 里的 SQLite 业务库。Cron 每秒 tick 按 TaskId 一行：每个 occurrence 只能有一个 TaskId，按 occurrence 去重计数，不只看速率。
//! 带 key 的 `POST /audit` 在替换前后发出，投递记录由基线与 HEAD 进程互相领取；按原 key 重发到 200 之后，`ledger` 与 `archive` 两个 durable 订阅者各恰好一行。

use super::cluster::Cluster;
use crate::rooms_cluster::client::Client;
use crate::support::idempotent::Keys;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const SETTLE_WITHIN: Duration = Duration::from_secs(60);
const PAUSE: Duration = Duration::from_millis(200);
const SUBSCRIBERS: [&str; 2] = ["ledger", "archive"];
/// 账本路由由这个文件提供；基线 revision 没有它时，只在全部承接进程都是 HEAD 的阶段读账本。
pub const SOURCE: &str = "examples/full-backend/src/ledger.rs";

pub struct Ledger {
    schedule: String,
    head: String,
    base_has_ledger: bool,
    keys: Vec<String>,
    occurrences: usize,
}

impl Ledger {
    pub fn new(head: &str, base_has_ledger: bool) -> Self {
        Self {
            schedule: String::new(),
            head: head.to_owned(),
            base_has_ledger,
            keys: Vec::new(),
            occurrences: 0,
        }
    }

    pub fn track(&mut self, schedule: String) {
        self.schedule = schedule;
    }

    pub fn readable(&self, cluster: &Cluster) -> bool {
        self.base_has_ledger || cluster.serving().all(|node| node.image == self.head)
    }

    /// 向每个承接进程各发一条带新 key 的发布；替换窗口里的 503 与 504 留到 `settle` 按原 key 重发。
    pub fn emit(&mut self, client: &Client, cluster: &Cluster, keys: &Keys) -> Result<()> {
        if !self.readable(cluster) {
            return Ok(());
        }
        for node in cluster.serving() {
            let key = keys.next();
            match post_audit(client, node.http, &key) {
                Some(200 | 503 | 504) | None => self.keys.push(key),
                Some(status) => bail!("POST /audit on node {} returned {status}", node.index),
            }
        }
        Ok(())
    }

    /// 全部 key 按原样重发到 200，再等每个订阅者各恰好一行；任何一行以上都是同一投递被接纳了两次。
    pub fn settle(&self, client: &Client, cluster: &Cluster) -> Result<String> {
        if !self.readable(cluster) {
            return Ok("audit=skipped(base has no ledger)".to_owned());
        }
        let ports: Vec<u16> = cluster.serving().map(|node| node.http).collect();
        let deadline = Instant::now() + SETTLE_WITHIN;
        let mut turn = 0;
        for key in &self.keys {
            while post_audit(client, ports[turn % ports.len()], key) != Some(200) {
                turn += 1;
                ensure!(
                    Instant::now() < deadline,
                    "resending audit {key} never got 200"
                );
                std::thread::sleep(PAUSE);
            }
        }
        let mut pending: Vec<&String> = self.keys.iter().collect();
        while !pending.is_empty() {
            let mut waiting = Vec::new();
            for key in pending {
                turn += 1;
                let path = format!("/audit/{key}");
                let response = client.request(ports[turn % ports.len()], "GET", &path, None);
                let rows = match response {
                    Ok(response) if response.status == 200 => {
                        serde_json::from_slice(&response.body)?
                    }
                    _ => Value::Null,
                };
                if !delivered_once(key, &rows)? {
                    waiting.push(key);
                }
            }
            pending = waiting;
            if !pending.is_empty() {
                ensure!(
                    Instant::now() < deadline,
                    "audit deliveries not recorded within {}s: {pending:?}",
                    SETTLE_WITHIN.as_secs()
                );
                std::thread::sleep(PAUSE);
            }
        }
        Ok(format!("audit keys={} once each", self.keys.len()))
    }

    /// 每个 occurrence 只能对应一个 TaskId；本阶段的 occurrence 数必须比上一阶段多，证明 Cron 在混跑中继续接纳。
    pub fn cron(&mut self, client: &Client, cluster: &Cluster) -> Result<String> {
        if !self.readable(cluster) {
            return Ok("occurrences=skipped(base has no ledger)".to_owned());
        }
        let port = cluster
            .serving()
            .next()
            .context("no container is serving")?
            .http;
        let path = format!("/cron/{}/runs", self.schedule);
        let response = client.request(port, "GET", &path, None)?;
        ensure!(
            response.status == 200,
            "GET {path} returned {}",
            response.status
        );
        let body: Value = serde_json::from_slice(&response.body)?;
        let occurrences = unique_occurrences(&body)?;
        ensure!(
            occurrences > self.occurrences,
            "Cron admitted no new occurrence: {occurrences} after {}",
            self.occurrences
        );
        self.occurrences = occurrences;
        Ok(format!("occurrences={occurrences} unique"))
    }
}

fn post_audit(client: &Client, port: u16, key: &str) -> Option<u16> {
    let body = serde_json::json!({ "text": key }).to_string();
    client
        .post_json_keyed(port, "/audit", key, body.as_bytes())
        .ok()
        .map(|response| response.status)
}

/// 读不到账本时继续等；读到超过一行立即失败。
pub(crate) fn delivered_once(key: &str, rows: &Value) -> Result<bool> {
    if rows.is_null() {
        return Ok(false);
    }
    let mut complete = true;
    for subscriber in SUBSCRIBERS {
        let count = rows[subscriber]
            .as_u64()
            .with_context(|| format!("audit {key}: {rows}"))?;
        ensure!(
            count <= 1,
            "audit {key} reached {subscriber} as {count} separate deliveries: {rows}"
        );
        complete &= count == 1;
    }
    Ok(complete)
}

pub(crate) fn unique_occurrences(body: &Value) -> Result<usize> {
    let runs = body["runs"]
        .as_array()
        .context("cron runs without a runs array")?;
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
    Ok(tasks.len())
}

#[cfg(test)]
mod tests {
    use super::{delivered_once, unique_occurrences};
    use serde_json::json;

    #[test]
    fn a_second_row_fails_and_a_missing_one_keeps_waiting() {
        assert!(delivered_once("k", &json!({"ledger": 1, "archive": 1})).unwrap());
        assert!(!delivered_once("k", &json!({"ledger": 1, "archive": 0})).unwrap());
        assert!(!delivered_once("k", &serde_json::Value::Null).unwrap());
        assert!(delivered_once("k", &json!({"ledger": 2, "archive": 1})).is_err());
    }

    #[test]
    fn occurrences_are_counted_once_and_a_second_task_fails() {
        let runs = json!({"runs": [
            {"occurrence": "a", "task_id": "1"},
            {"occurrence": "b", "task_id": "2"},
        ]});
        assert_eq!(unique_occurrences(&runs).unwrap(), 2);
        let duplicated = json!({"runs": [
            {"occurrence": "a", "task_id": "1"},
            {"occurrence": "a", "task_id": "3"},
        ]});
        let error = unique_occurrences(&duplicated).unwrap_err().to_string();
        assert!(error.contains("admitted as 2 Tasks"), "{error}");
    }
}
