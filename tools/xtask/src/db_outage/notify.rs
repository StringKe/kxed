//! C4 的 notify 一步：业务库故障前后用 `POST /notify/{subject}` 发在线推送，收件人的 WebSocket 连在第一个进程上；故障前的通知立即送达，故障发生时还没被 relay 领取的行留在 outbox，故障期间 relay 的失败轮数增长、新的发送回 503，恢复后每条通知都送达收件人；推送之后、结算之前遇到数据库故障的行会重推，客户端按 `body.id` 去重，重复条数单独报告。

use super::bounds;
use super::docker::Container;
use super::outage::Fault;
use super::run::Run;
use crate::protocol::ws_client::{Payload, WsClient};
use crate::rooms_cluster::client::series;
use anyhow::{anyhow, bail, ensure, Result};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const SUBJECT: &str = "4001";
const BATCH: usize = 6;
const SEND_RETRY: Duration = Duration::from_secs(15);
const LATE_LIMIT: Duration = Duration::from_secs(90);
const FAILURES: &str = "kxed_notify_relay_round_failure_total";

struct Receiver {
    frames: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Receiver {
    fn connect(port: u16, token: &str) -> Result<Self> {
        let mut socket = WsClient::connect_with_bearer(
            "127.0.0.1",
            port,
            "127.0.0.1",
            "/ws",
            Some(token),
            Duration::from_secs(10),
        )?;
        socket.recv()?;
        socket.set_read_timeout(Duration::from_millis(200))?;
        let frames = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (sink, flag) = (Arc::clone(&frames), Arc::clone(&stop));
        let handle = std::thread::spawn(move || {
            while !flag.load(Ordering::Acquire) {
                match socket.recv() {
                    Ok(Payload::Text(text)) => {
                        if let Some(id) = notification_id(&text) {
                            sink.lock().expect("notification frames").push(id);
                        }
                    }
                    Ok(Payload::Binary(_)) => {}
                    Err(_) => std::thread::sleep(Duration::from_millis(50)),
                }
            }
        });
        Ok(Self {
            frames,
            stop,
            handle: Some(handle),
        })
    }

    fn received(&self) -> Vec<String> {
        self.frames.lock().expect("notification frames").clone()
    }

    fn has(&self, ids: &[String]) -> bool {
        let seen: BTreeSet<String> = self.received().into_iter().collect();
        ids.iter().all(|id| seen.contains(id))
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn notification_id(text: &str) -> Option<String> {
    let frame: Value = serde_json::from_str(text).ok()?;
    if frame["kind"] != "kxed.notification" {
        return None;
    }
    frame["body"]["id"].as_str().map(str::to_owned)
}

impl Run<'_> {
    fn failures(&self) -> f64 {
        self.ports()
            .iter()
            .map(|(_, port)| {
                self.client
                    .metrics(*port)
                    .and_then(|text| series(&text, FAILURES))
                    .unwrap_or(0.0)
            })
            .sum()
    }

    fn send_notices(&self, count: usize, tag: &str) -> Result<Vec<String>> {
        let ports = self.ports();
        (0..count)
            .map(|index| {
                let port = ports[index % ports.len()].1;
                // 前一步故障恢复后连接池里还有失效连接，第一批请求会得到 500，重试到池里换成新连接。
                crate::protocol::retry("a notification", SEND_RETRY, || {
                    let probe = self.client.notify(port, SUBJECT, &format!("{tag}-{index}"));
                    match (probe.status, probe.body.as_str()) {
                        (Some(200), Some(id)) if !id.is_empty() => Ok(id.to_owned()),
                        _ => bail!("notify on {port}: {}", probe.describe()),
                    }
                })
            })
            .collect()
    }

    /// 超时后再等一段，区分「迟到」与「丢失」，并带上各进程的投递结局计数。
    fn lateness(&self, receiver: &Receiver, sent: &[String]) -> String {
        let started = Instant::now();
        let late = wait_for(receiver, sent, LATE_LIMIT).is_ok();
        let outcomes: Vec<String> = self
            .ports()
            .iter()
            .map(|(node, port)| {
                let text = self.client.metrics(*port).unwrap_or_default();
                let counts: Vec<&str> = text
                    .lines()
                    .filter(|line| line.starts_with("kxed_notify_deliveries_total"))
                    .collect();
                format!("node {node}: {counts:?}")
            })
            .collect();
        match late {
            true => format!(
                "arrived {}ms after the deadline; {outcomes:?}",
                started.elapsed().as_millis()
            ),
            false => format!("never arrived within {LATE_LIMIT:?} more; {outcomes:?}"),
        }
    }

    pub fn notify_outage(
        &mut self,
        store: &Container,
        fault: Fault<'_>,
        token: &str,
    ) -> Result<()> {
        let scene = format!(
            "C4 {} {}-{} notify",
            self.label,
            fault.name(),
            store.kind.name()
        );
        let settle = bounds::notify(store.kind);
        // 上一步的故障刚撤销，/ws 在 readiness 恢复之前回 503。
        self.wait_readiness(200, Instant::now(), bounds::recovery(store.kind))
            .map_err(|error| error.context(format!("{scene}: before connecting")))?;
        let receiver = Receiver::connect(self.ports()[0].1, token)?;
        let mut sent = self.send_notices(3, "before")?;
        wait_for(&receiver, &sent, settle)
            .map_err(|error| error.context(format!("{scene}: before the outage")))?;
        let batch = self.send_notices(BATCH, "batch")?;
        let pending = batch
            .iter()
            .filter(|id| !receiver.has(std::slice::from_ref(id)))
            .count();
        sent.extend(batch);
        ensure!(
            pending > 0,
            "{scene}: every notification was delivered before the fault, so nothing was in the outbox when it hit"
        );
        let failures = self.failures();
        fault.inject(store)?;
        let injected = Instant::now();
        let refused = self.client.notify(self.ports()[0].1, SUBJECT, "during");
        ensure!(
            matches!(refused.status, Some(500..=504)) && refused.elapsed <= bounds::request(),
            "{scene}: a notification was accepted or answered unexpectedly while the database is down: {}",
            refused.describe()
        );
        let grown = loop {
            let now = self.failures();
            if now > failures {
                break now - failures;
            }
            ensure!(
                injected.elapsed() <= bounds::readiness(store.kind),
                "{scene}: relay round failures did not grow while the database is down"
            );
            std::thread::sleep(super::run::POLL);
        };
        self.ensure_alive()?;
        let backlog = fault.retransmit_backlog(injected.elapsed());
        fault.clear(store)?;
        self.wait_readiness(200, Instant::now(), bounds::recovery(store.kind) + backlog)?;
        let restored = Instant::now();
        let recovered = crate::protocol::retry(
            "a notification after the outage",
            bounds::recovery(store.kind),
            || self.send_notices(1, "after"),
        )?;
        sent.extend(recovered);
        wait_for(&receiver, &sent, settle + backlog).map_err(|error| {
            let verdict = self.lateness(&receiver, &sent);
            error.context(format!("{scene}: after the outage; {verdict}"))
        })?;
        std::thread::sleep(bounds::NOTIFY_QUIET);
        let received = receiver.received();
        let unique: BTreeSet<&String> = received.iter().collect();
        let expected: BTreeSet<&String> = sent.iter().collect();
        ensure!(
            expected.is_subset(&unique),
            "{scene}: {} of {} sent notifications were never received: {unique:?} vs {expected:?}",
            expected.difference(&unique).count(),
            sent.len()
        );
        self.ensure_alive()?;
        println!(
            "{scene} PASS sent={} pending_at_fault={pending} relay_failures=+{grown} delivered_after={}ms duplicates={} unconfirmed_extra={}",
            sent.len(),
            restored.elapsed().as_millis(),
            received.len() - unique.len(),
            unique.len() - expected.len()
        );
        Ok(())
    }
}

fn wait_for(receiver: &Receiver, ids: &[String], within: Duration) -> Result<()> {
    let started = Instant::now();
    while !receiver.has(ids) {
        if started.elapsed() > within {
            let seen = receiver.received();
            return Err(anyhow!(
                "notifications {ids:?} not all received within {}ms, got {seen:?}",
                within.as_millis()
            ));
        }
        std::thread::sleep(super::run::POLL);
    }
    Ok(())
}
