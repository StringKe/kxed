//! 确定性的 `task_commit_unknown`，对账结局之和为 0 说明判据没有走到。表锁：写入在服务端排队，接纳期限到期时事务回滚，原写入没落盘，重提后候选查不到（replaced）。
//! 丢应答：数据源发出的含 COMMIT 的报文被丢弃，原写入已落盘，重提返回候选 id（landed）。

use super::bounds;
use super::client::sleep_path;
use super::docker::Container;
use super::outage::PROBE_MS;
use super::run::Run;
use crate::support::idempotent::{classify, Submitted, Tally, Unconfirmed};
use anyhow::{anyhow, ensure, Result};
use std::time::{Duration, Instant};

/// 长于接纳期限，504 返回之后锁仍在。
const HOLD: Duration = Duration::from_secs(5);
const ATTEMPTS: usize = 3;
const PER_NODE: usize = 4;

impl Run<'_> {
    pub fn late_commit(&mut self, sql: &Container) -> Result<Tally> {
        let scene = format!("C4 {} late-commit-{}", self.label, sql.kind.name());
        self.until_unconfirmed(sql, &scene, |run| {
            let lock = sql.hold_task_lock(HOLD)?;
            let unconfirmed = run.submit_while_locked();
            lock.release()?;
            unconfirmed
        })
    }

    pub fn reply_loss(&mut self, sql: &Container, image: &str) -> Result<Tally> {
        let scene = format!("C4 {} reply-loss-{}", self.label, sql.kind.name());
        self.until_unconfirmed(sql, &scene, |run| {
            sql.drop_commit_replies(image)?;
            let unconfirmed = run.submit_while_locked();
            sql.restore_commit_replies(image)?;
            unconfirmed
        })
    }

    fn until_unconfirmed(
        &mut self,
        sql: &Container,
        scene: &str,
        mut inject: impl FnMut(&Self) -> Result<Vec<Unconfirmed>>,
    ) -> Result<Tally> {
        let mut tally = Tally::default();
        for _ in 0..ATTEMPTS {
            let held = Instant::now();
            let unconfirmed = inject(self)?;
            if unconfirmed.is_empty() {
                println!("{scene} attempt without a task_commit_unknown");
                continue;
            }
            let recovery = bounds::recovery(sql.kind);
            let mut tasks = Vec::new();
            let resubmitted = self.resubmit_unconfirmed(&unconfirmed, recovery, &mut tasks)?;
            self.settle(&tasks, Instant::now(), bounds::tasks(sql.kind))
                .map_err(|error| error.context(scene.to_owned()))?;
            let batch = self.resolve_candidates(&unconfirmed, &resubmitted, recovery)?;
            tally.landed += batch.landed;
            tally.replaced += batch.replaced;
            self.ensure_alive()?;
            println!(
                "{scene} held={}ms unconfirmed={} {batch}",
                held.elapsed().as_millis(),
                unconfirmed.len()
            );
            break;
        }
        ensure!(
            tally.landed + tally.replaced > 0,
            "{scene}: no submission ended as task_commit_unknown in {ATTEMPTS} attempts"
        );
        Ok(tally)
    }

    /// 每个进程同时发出几条带新键的提交；504 `task_commit_unknown` 的进入对账，503 是确定未写入，不对账。
    fn submit_while_locked(&self) -> Result<Vec<Unconfirmed>> {
        let ports = self.ports();
        let client = &self.client;
        let probes = std::thread::scope(|scope| {
            let handles: Vec<_> = ports
                .iter()
                .flat_map(|&(_, port)| (0..PER_NODE).map(move |_| port))
                .map(|port| {
                    let key = self.keys.next();
                    let sent = key.clone();
                    (
                        key,
                        scope.spawn(move || client.submit(port, PROBE_MS, &sent)),
                    )
                })
                .collect();
            handles
                .into_iter()
                .map(|(key, handle)| {
                    handle
                        .join()
                        .map(|probe| (key, probe))
                        .map_err(|_| anyhow!("probe thread panicked"))
                })
                .collect::<Result<Vec<_>>>()
        })?;
        Ok(probes
            .into_iter()
            .filter_map(|(key, probe)| match classify(probe.status, &probe.body) {
                Submitted::CommitUnknown(candidate) => Some(Unconfirmed {
                    key,
                    path: sleep_path(PROBE_MS),
                    candidate,
                }),
                _ => None,
            })
            .collect())
    }
}
