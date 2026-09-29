use super::bounds;
use super::client::{task_id, Probe};
use super::docker::Container;
use super::run::{Run, Task};
use anyhow::{anyhow, ensure, Result};
use std::time::{Duration, Instant};

/// 故障期间与恢复后探测用的短任务；它们与故障前的批次一起等待终态。
pub const PROBE_MS: u64 = 200;

#[derive(Clone, Copy)]
pub enum Fault {
    /// `docker stop -t 0`：进程被杀，连接被拒或被重置。
    Stop,
    /// `docker pause`：连接仍在，报文无人应答。
    Pause,
}

impl Fault {
    fn name(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::Pause => "pause",
        }
    }

    fn inject(self, store: &Container) -> Result<()> {
        match self {
            Self::Stop => store.stop(),
            Self::Pause => store.pause(),
        }
    }

    fn clear(self, store: &Container) -> Result<()> {
        match self {
            Self::Stop => store.resume(),
            Self::Pause => store.unpause(),
        }
    }
}

impl Run<'_> {
    /// `tasks_on_store` 为真时故障的是 Task 存储：故障前提交一批跨越故障的任务，故障中的提交必须 503；
    /// 否则故障不涉及 Task，故障中的提交必须照常成功。
    pub fn outage(&mut self, store: &Container, fault: Fault, tasks_on_store: bool) -> Result<()> {
        let scene = format!("C4 {} {}-{}", self.label, fault.name(), store.kind.name());
        let before = self.started()?;
        let mut tasks = if tasks_on_store {
            self.submit_batch()?
        } else {
            Vec::new()
        };
        fault.inject(store)?;
        let injected = Instant::now();
        let mut worst = Duration::ZERO;
        for (node, plugins, submit) in self.probe_rounds(2)? {
            ensure!(
                plugins.failed_fast(),
                "{scene}: /plugins on node {node} while {} is down: {}",
                store.name(),
                plugins.describe()
            );
            self.visits.record(&plugins, node)?;
            worst = worst.max(plugins.elapsed);
            if tasks_on_store {
                let rejected = submit.status == Some(503) && submit.elapsed <= bounds::request();
                ensure!(
                    rejected,
                    "{scene}: task submission on node {node}: {}",
                    submit.describe()
                );
                worst = worst.max(submit.elapsed);
            } else {
                let id = task_id(&submit)?;
                tasks.push(Task {
                    id,
                    millis: PROBE_MS,
                });
            }
        }
        let readiness = bounds::readiness(store.kind);
        let flipped = self.wait_readiness(503, injected, readiness)?;
        self.ensure_alive()?;
        println!(
            "{scene} down max_latency={}ms bound={}ms readyz=503 after={}ms bound={}ms",
            worst.as_millis(),
            bounds::request().as_millis(),
            flipped.as_millis(),
            readiness.as_millis()
        );

        fault.clear(store)?;
        let restored = Instant::now();
        let recovery = bounds::recovery(store.kind);
        self.recover(restored, recovery, &mut tasks)?;
        let recovered = restored.elapsed();
        let settle = bounds::tasks(store.kind);
        if let Err(error) = self.settle(&tasks, restored, settle) {
            let ids: Vec<&str> = tasks.iter().map(|task| task.id.as_str()).collect();
            return Err(error.context(store.diagnose(&ids)));
        }
        self.ensure_alive()?;
        let executions = self.started()? - before;
        ensure!(
            executions >= tasks.len() as f64,
            "{scene}: {} tasks succeeded but only {executions} executions started",
            tasks.len()
        );
        println!(
            "{scene} PASS recovered={}ms bound={}ms tasks={} settled={}ms bound={}ms executions={executions} session_skipped={}",
            recovered.as_millis(),
            recovery.as_millis(),
            tasks.len(),
            restored.elapsed().as_millis(),
            settle.as_millis(),
            self.visits.skipped
        );
        Ok(())
    }

    /// 每个进程在独立线程里各发一次 `/plugins` 与一次提交，hang 场景下各进程的等待并行发生。
    fn probe_rounds(&self, rounds: usize) -> Result<Vec<(usize, Probe, Probe)>> {
        let ports = self.ports();
        let client = &self.client;
        let mut outcomes = Vec::new();
        for _ in 0..rounds {
            std::thread::scope(|scope| -> Result<()> {
                let handles: Vec<_> = ports
                    .iter()
                    .map(|&(node, port)| {
                        scope.spawn(move || {
                            (node, client.plugins(port), client.submit(port, PROBE_MS))
                        })
                    })
                    .collect();
                for handle in handles {
                    let outcome = handle
                        .join()
                        .map_err(|_| anyhow!("probe thread panicked"))?;
                    outcomes.push(outcome);
                }
                Ok(())
            })?;
        }
        Ok(outcomes)
    }
}
