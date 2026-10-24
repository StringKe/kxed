use super::bounds;
use super::client::{task_id, Client, Visits};
use super::ledger::Ledger;
use crate::rooms_cluster::spawn::Cluster;
use crate::support::idempotent::Keys;
use anyhow::{bail, ensure, Result};
use std::time::{Duration, Instant};

pub const POLL: Duration = Duration::from_millis(250);
pub const BASELINE_READY: Duration = Duration::from_secs(30);

pub struct Task {
    pub id: String,
    pub millis: u64,
}

/// 一个矩阵格子里的一组进程，以及跨故障延续的 session 账本。
pub struct Run<'a> {
    pub label: String,
    pub client: Client,
    pub keys: Keys,
    pub visits: Visits,
    pub ledger: Ledger,
    pub cluster: &'a mut Cluster,
}

impl Run<'_> {
    pub fn ports(&self) -> Vec<(usize, u16)> {
        self.cluster
            .nodes
            .iter()
            .map(|node| (node.index, node.http))
            .collect()
    }

    pub fn wait_readiness(
        &self,
        expected: u16,
        since: Instant,
        bound: Duration,
    ) -> Result<Duration> {
        let ports = self.ports();
        loop {
            let states: Vec<Option<u16>> = ports
                .iter()
                .map(|(_, port)| self.client.ready(*port))
                .collect();
            if states.iter().all(|state| *state == Some(expected)) {
                return Ok(since.elapsed());
            }
            if since.elapsed() > bound {
                bail!(
                    "readiness {states:?} did not become {expected} within {}ms",
                    bound.as_millis()
                );
            }
            std::thread::sleep(POLL);
        }
    }

    /// 首次访问取得 cookie，随后逐个进程访问：共享的 Redis session 让计数跨进程连续递增。
    /// `/readyz` 转 200 之后机器负载高时首个 `/plugins` 仍可能是带 `Retry-After` 的 503，这是合同应答，在 `BASELINE_READY` 内重试。
    pub fn baseline(&mut self) -> Result<()> {
        let ports = self.ports();
        let first = crate::protocol::retry("baseline /plugins", BASELINE_READY, || {
            let probe = self.client.establish(ports[0].1)?;
            ensure!(probe.status == Some(200), "{}", probe.describe());
            Ok(probe)
        })?;
        ensure!(
            first.body["backend"] == "shared" && first.body["redis"] == "ready",
            "full-backend does not run on the shared Redis: {}",
            first.describe()
        );
        ensure!(
            self.visits.record(&first, 0)?,
            "baseline /plugins: {}",
            first.describe()
        );
        for &(node, port) in &ports[1..] {
            let probe = crate::protocol::retry("baseline /plugins", BASELINE_READY, || {
                let probe = self.client.plugins(port);
                ensure!(probe.status == Some(200), "{}", probe.describe());
                Ok(probe)
            })?;
            ensure!(
                self.visits.record(&probe, node)?,
                "baseline /plugins on node {node}: {}",
                probe.describe()
            );
        }
        println!(
            "C4 {} baseline visits={} across {} nodes",
            self.label,
            self.visits.last(),
            ports.len()
        );
        Ok(())
    }

    /// 故障前提交的一批任务按 `SLEEPS_MS` 递增，短的在故障前完成，长的跨越故障仍在执行。
    /// 负载高时共享限流的 Redis 检查可能超过 `backend_timeout`，得到带 `Retry-After` 的 503；同键重提是幂等的。
    pub fn submit_batch(&self) -> Result<Vec<Task>> {
        let ports = self.ports();
        bounds::SLEEPS_MS
            .iter()
            .enumerate()
            .map(|(index, &millis)| {
                let port = ports[index % ports.len()].1;
                let key = self.keys.next();
                let id = crate::protocol::retry(
                    "task submission before the outage",
                    BASELINE_READY,
                    || task_id(&self.client.submit(port, millis, &key)),
                )?;
                Ok(Task { id, millis })
            })
            .collect()
    }

    /// 本机开始执行的 Now 触发 Normal Task 总数；Cron heartbeat 记在 `trigger="cron"`，不混入。
    pub fn started(&self) -> Result<f64> {
        self.ports()
            .iter()
            .map(|(_, port)| self.client.started(*port))
            .sum()
    }

    pub fn ensure_alive(&mut self) -> Result<()> {
        for node in &mut self.cluster.nodes {
            let index = node.index;
            if let Some(child) = node.child() {
                if let Some(status) = child.try_wait()? {
                    bail!("node {index} exited with {status}");
                }
            }
        }
        Ok(())
    }
}
