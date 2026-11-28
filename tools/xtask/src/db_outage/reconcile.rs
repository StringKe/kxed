use super::outage::PROBE_MS;
use super::run::{Run, Task};
use crate::support::idempotent::{self, Tally, Unconfirmed};
use anyhow::Result;
use std::time::Duration;

impl Run<'_> {
    /// 故障中收到 504 的提交在恢复后按原键重提，重提接纳的 Task 与其他 Task 一起等终态。
    pub fn resubmit_unconfirmed(
        &self,
        unconfirmed: &[Unconfirmed],
        within: Duration,
        tasks: &mut Vec<Task>,
    ) -> Result<Vec<String>> {
        let ports = self.ports();
        let mut turn = 0;
        let mut resubmitted = Vec::with_capacity(unconfirmed.len());
        for entry in unconfirmed {
            let id = idempotent::resubmit(&entry.key, &entry.path, within, |path, key| {
                let port = ports[turn % ports.len()].1;
                turn += 1;
                self.client.post_keyed(port, path, key)
            })?;
            tasks.push(Task {
                id: id.clone(),
                millis: PROBE_MS,
            });
            resubmitted.push(id);
        }
        Ok(resubmitted)
    }

    /// 重提的 Task 已经成功后再查候选 id：唯一键约束下候选此后不会再出现，查到即同一个键产生了两个 Task。
    pub fn resolve_candidates(
        &self,
        unconfirmed: &[Unconfirmed],
        resubmitted: &[String],
        within: Duration,
    ) -> Result<Tally> {
        let ports = self.ports();
        let mut turn = 0;
        let mut tally = Tally::default();
        for (entry, id) in unconfirmed.iter().zip(resubmitted) {
            let settled = idempotent::resolve(&entry.candidate, id, within, |candidate| {
                let port = ports[turn % ports.len()].1;
                turn += 1;
                self.client.lookup(port, candidate)
            })?;
            tally.record(settled);
        }
        Ok(tally)
    }
}
