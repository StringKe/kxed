//! C6 的 `AuditEvent` 对账。负载里每次发射带唯一 action 与 `Idempotency-Key`，按结局记下：
//! 200 与按原键重发到 200 的 action 在共享账本里 ledger 与 archive 各恰好一行，503 的 action 没有行（两种结局由 `write_lock` 制造）；
//! `every_process` 订阅在安静窗口里经一个进程发射若干次，每个存活进程请求来源的计数各涨同样的次数。

use super::load::{has_code, Stats};
use crate::rooms_cluster::client::{series, Client};
use crate::rooms_cluster::spawn::Cluster;
use crate::support::idempotent::Keys;
use anyhow::{bail, ensure, Result};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// full-backend 的 Cron 心跳每 30s 也发一条 `AuditEvent`，记在 `source="cron"`；探针只读请求发出的这一条序列。
const EVERY_PROCESS: &str = "full_backend_audit_every_process_total{source=\"request\"}";
const PROBES: u64 = 5;
const SETTLE: Duration = Duration::from_secs(60);
const QUIET: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Accepted,
    /// 503：durable 投递一条都没有接纳。
    Rejected,
    /// 504 `task_commit_unknown`、`event_partially_admitted` 或没有拿到应答：按原键重发收敛。
    Unconfirmed,
}

pub struct Emitted {
    pub action: String,
    pub key: String,
    pub outcome: Outcome,
}

pub fn body(action: &str) -> String {
    format!(r#"{{"text":"{action}"}}"#)
}

/// 返回 `None` 的应答是缺陷线索，由负载统计记为 unexpected。
pub fn classify(outcome: &Result<(u16, Vec<u8>)>) -> Option<Outcome> {
    match outcome {
        Ok((200, _)) => Some(Outcome::Accepted),
        Ok((503, _)) => Some(Outcome::Rejected),
        Ok((504, body)) if is_unconfirmed(body) => Some(Outcome::Unconfirmed),
        Ok(_) => None,
        Err(_) => Some(Outcome::Unconfirmed),
    }
}

pub fn is_unconfirmed(body: &[u8]) -> bool {
    has_code(body, "task_commit_unknown") || has_code(body, "event_partially_admitted")
}

/// 一次带唯一 action 与同名 `Idempotency-Key` 的发射，结局记入 `emissions` 待检查点对账。
pub fn emit(client: &Client, port: u16, stats: &Stats, emissions: &Emissions, keys: &Keys) {
    if !emissions.begin() {
        return;
    }
    let key = keys.next();
    let started = Instant::now();
    let outcome = client
        .post_json_keyed(port, "/audit", &key, body(&key).as_bytes())
        .map(|response| (response.status, response.body));
    let emitted = classify(&outcome).map(|outcome| Emitted {
        action: key.clone(),
        key,
        outcome,
    });
    stats.record("audit emit", port, started, outcome);
    emissions.finish(emitted);
}

#[derive(Default)]
pub struct Emissions {
    records: Mutex<Vec<Emitted>>,
    paused: AtomicBool,
    in_flight: AtomicUsize,
}

impl Emissions {
    /// 先占在途名额再看暂停标志：`pause` 置位并等在途归零之后，不会再有发射开始。
    pub fn begin(&self) -> bool {
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        if self.paused.load(Ordering::SeqCst) {
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            return false;
        }
        true
    }

    pub fn finish(&self, emitted: Option<Emitted>) {
        if let Some(emitted) = emitted {
            self.records.lock().expect("emissions lock").push(emitted);
        }
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
    }

    fn pause(&self) -> Result<()> {
        self.paused.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + QUIET;
        while self.in_flight.load(Ordering::SeqCst) > 0 {
            ensure!(
                Instant::now() < deadline,
                "audit emits stayed in flight for {QUIET:?}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
    }

    pub fn drain(&self) -> Vec<Emitted> {
        std::mem::take(&mut *self.records.lock().expect("emissions lock"))
    }

    /// 上次 `drain` 之后返回 503 与确认未知的发射条数。
    pub fn outcomes(&self) -> (usize, usize) {
        let records = self.records.lock().expect("emissions lock");
        let count = |outcome| {
            records
                .iter()
                .filter(|entry| entry.outcome == outcome)
                .count()
        };
        (count(Outcome::Rejected), count(Outcome::Unconfirmed))
    }
}

#[derive(Debug, Default)]
pub struct Ledger {
    pub delivered: usize,
    pub resent: usize,
    pub rejected: usize,
}

fn serving(cluster: &Cluster) -> Vec<u16> {
    cluster
        .nodes
        .iter()
        .filter(|node| node.serving())
        .map(|node| node.http)
        .collect()
}

/// 未确认的发射按原键、原内容重发到 200；之后每个该落账的 action 恰好一行，503 的 action 没有行。
pub fn reconcile(client: &Client, cluster: &Cluster, emitted: Vec<Emitted>) -> Result<Ledger> {
    let ports = serving(cluster);
    let mut ledger = Ledger::default();
    let mut expected = Vec::new();
    for (turn, entry) in emitted.into_iter().enumerate() {
        match entry.outcome {
            Outcome::Accepted => expected.push(entry.action),
            Outcome::Rejected => {
                ledger.rejected += 1;
                rows_settle(client, &ports, turn, &entry.action, 0)?;
            }
            Outcome::Unconfirmed => {
                resend(client, &ports, turn, &entry)?;
                ledger.resent += 1;
                expected.push(entry.action);
            }
        }
    }
    for (turn, action) in expected.iter().enumerate() {
        rows_settle(client, &ports, turn, action, 1)?;
        ledger.delivered += 1;
    }
    Ok(ledger)
}

fn resend(client: &Client, ports: &[u16], turn: usize, entry: &Emitted) -> Result<()> {
    let deadline = Instant::now() + SETTLE;
    let body = body(&entry.action);
    for attempt in turn.. {
        let port = ports[attempt % ports.len()];
        let response = client.post_json_keyed(port, "/audit", &entry.key, body.as_bytes());
        let outcome = response.map(|response| (response.status, response.body));
        match classify(&outcome) {
            Some(Outcome::Accepted) => return Ok(()),
            Some(_) => {}
            None => bail!(
                "resending audit {} returned {:?}",
                entry.action,
                outcome.ok()
            ),
        }
        ensure!(
            Instant::now() < deadline,
            "audit {} was not admitted within {SETTLE:?}",
            entry.action
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    unreachable!("the resend loop only ends by returning")
}

/// 两个 durable 订阅者各自的行数等于 `want` 才算落定；任何时刻超过 1 行即重复投递。
fn rows_settle(client: &Client, ports: &[u16], turn: usize, action: &str, want: u64) -> Result<()> {
    let deadline = Instant::now() + SETTLE;
    for attempt in turn.. {
        let port = ports[attempt % ports.len()];
        if let Ok(response) = client.request(port, "GET", &format!("/audit/{action}"), None) {
            if response.status == 200 {
                let rows: serde_json::Value = serde_json::from_slice(&response.body)?;
                let (ledger, archive) = (rows["ledger"].as_u64(), rows["archive"].as_u64());
                ensure!(
                    ledger <= Some(1) && archive <= Some(1),
                    "audit {action} was delivered more than once: {rows}"
                );
                if ledger == Some(want) && archive == Some(want) {
                    return Ok(());
                }
                ensure!(
                    want == 1,
                    "rejected audit {action} reached the ledger: {rows}"
                );
            }
        }
        ensure!(
            Instant::now() < deadline,
            "audit {action} did not settle at {want} row per durable subscriber within {SETTLE:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    unreachable!("the settle loop only ends by returning")
}

/// 暂停审计负载，等各进程计数稳定后经一个进程发射 `PROBES` 次，每个存活进程的 `every_process` 计数恰好各涨 `PROBES`。
pub fn every_process(
    client: &Client,
    cluster: &Cluster,
    emissions: &Emissions,
    round: &str,
) -> Result<u64> {
    emissions.pause()?;
    let result = probe_every_process(client, cluster, round);
    emissions.resume();
    result
}

fn probe_every_process(client: &Client, cluster: &Cluster, round: &str) -> Result<u64> {
    let ports = serving(cluster);
    let before = stable_counts(client, &ports)?;
    for probe in 0..PROBES {
        let action = format!("every-{round}-{probe}");
        let key = format!("mixed-every-{}-{round}-{probe}", ports[0]);
        let deadline = Instant::now() + SETTLE;
        loop {
            let response =
                client.post_json_keyed(ports[0], "/audit", &key, body(&action).as_bytes())?;
            match response.status {
                200 => break,
                // 503 时 durable 投递一条都没接纳，缺省与 every_process 订阅也还没执行。
                503 if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(200)),
                status => bail!("every_process probe emit returned {status}"),
            }
        }
    }
    let deadline = Instant::now() + QUIET;
    loop {
        let grown = deltas(client, &ports, &before)?;
        if grown.iter().all(|delta| *delta == PROBES) {
            break;
        }
        ensure!(
            grown.iter().all(|delta| *delta <= PROBES),
            "every_process subscriber ran more than once per process: {grown:?} for {PROBES} emits"
        );
        ensure!(
            Instant::now() < deadline,
            "every_process subscriber counts reached {grown:?}, expected {PROBES} on every serving process"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_secs(1));
    let grown = deltas(client, &ports, &before)?;
    ensure!(
        grown.iter().all(|delta| *delta == PROBES),
        "every_process subscriber counts moved to {grown:?} after settling at {PROBES}"
    );
    Ok(PROBES)
}

fn deltas(client: &Client, ports: &[u16], before: &[u64]) -> Result<Vec<u64>> {
    Ok(counts(client, ports)?
        .iter()
        .zip(before)
        .map(|(now, before)| now.saturating_sub(*before))
        .collect())
}

/// 故障窗口里发射的事件可能还在路上：相隔 500ms 的两次读数相同才作基线。
fn stable_counts(client: &Client, ports: &[u16]) -> Result<Vec<u64>> {
    let deadline = Instant::now() + QUIET;
    let mut last = counts(client, ports)?;
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let now = counts(client, ports)?;
        if now == last {
            return Ok(now);
        }
        ensure!(
            Instant::now() < deadline,
            "every_process counts kept moving for {QUIET:?}"
        );
        last = now;
    }
}

/// 进程首次执行订阅之前没有这条序列，按 0 计。
fn counts(client: &Client, ports: &[u16]) -> Result<Vec<u64>> {
    ports
        .iter()
        .map(|port| {
            let text = client.metrics(*port)?;
            let present = text
                .lines()
                .any(|line| line.starts_with(&format!("{EVERY_PROCESS} ")));
            Ok(if present {
                series(&text, EVERY_PROCESS)? as u64
            } else {
                0
            })
        })
        .collect()
}
