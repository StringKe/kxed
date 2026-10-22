//! 确定性的 `task_commit_unknown`：Task 记录表被排他锁住时，提交的写入语句已在服务端排队，接纳期限（full-backend 为 2s）
//! 到期得到带候选 TaskId 的 504；锁释放后原写入照常落盘。恢复后按原键重提，候选 id 要么就是重提接纳的 Task（landed），
//! 要么查不到（replaced），两者之和为 0 说明这条判据没有走到。

use super::bounds;
use super::client::sleep_path;
use super::docker::Container;
use super::outage::PROBE_MS;
use super::run::Run;
use crate::support::idempotent::{classify, Submitted, Tally, Unconfirmed};
use anyhow::{anyhow, Result};
use std::time::{Duration, Instant};

/// 长于接纳期限，504 返回之后锁仍在。
const HOLD: Duration = Duration::from_secs(5);
const ATTEMPTS: usize = 3;
const PER_NODE: usize = 4;

impl Run<'_> {
    pub fn late_commit(&mut self, sql: &Container) -> Result<Tally> {
        let mut tally = Tally::default();
        let scene = format!("C4 {} late-commit-{}", self.label, sql.kind.name());
        for _ in 0..ATTEMPTS {
            let lock = sql.hold_task_lock(HOLD)?;
            let held = Instant::now();
            let unconfirmed = self.submit_while_locked();
            lock.release()?;
            let unconfirmed = unconfirmed?;
            if unconfirmed.is_empty() {
                continue;
            }
            let recovery = bounds::recovery(sql.kind);
            let mut tasks = Vec::new();
            let resubmitted = self.resubmit_unconfirmed(&unconfirmed, recovery, &mut tasks)?;
            self.settle(&tasks, Instant::now(), bounds::tasks(sql.kind))
                .map_err(|error| error.context(scene.clone()))?;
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
