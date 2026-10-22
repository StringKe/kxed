use super::bounds;
use super::client::{sleep_path, Probe};
use super::docker::Container;
use super::observe::Observed;
use super::run::Run;
use crate::support::idempotent::{classify, Submitted, Tally, Unconfirmed};
use anyhow::{anyhow, ensure, Result};
use std::time::{Duration, Instant};

/// 故障期间与恢复后探测用的短任务；它们与故障前的批次一起等待终态。
pub const PROBE_MS: u64 = 200;

#[derive(Clone, Copy)]
pub enum Fault<'a> {
    /// `docker stop -t 0`：进程被杀，连接被拒或被重置。
    Stop,
    /// `docker pause`：连接仍在，内核照常确认，报文无人处理。
    Pause,
    /// 数据源网络命名空间里 iptables DROP 服务端口入站包：不确认、不复位，携带辅助镜像名。
    Blackhole(&'a str),
}

impl Fault<'_> {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::Pause => "pause",
            Self::Blackhole(_) => "blackhole",
        }
    }

    pub(super) fn inject(self, store: &Container) -> Result<()> {
        match self {
            Self::Stop => store.stop(),
            Self::Pause => store.pause(),
            Self::Blackhole(image) => store.blackhole(image),
        }
    }

    pub(super) fn clear(self, store: &Container) -> Result<()> {
        match self {
            Self::Stop => store.resume(),
            Self::Pause => store.unpause(),
            Self::Blackhole(image) => store.unblackhole(image),
        }
    }

    /// 连接不断、报文无人应答：请求可能挂到 handler 期限。
    pub(super) fn hangs(self) -> bool {
        !matches!(self, Self::Stop)
    }

    /// 丢包期间重传间隔按指数退避，恢复后下一次重传最迟在故障时长之后才到，恢复上限加上这段。
    pub(super) fn retransmit_backlog(self, lasted: Duration) -> Duration {
        match self {
            Self::Blackhole(_) => lasted,
            Self::Stop | Self::Pause => Duration::ZERO,
        }
    }
}

impl Run<'_> {
    /// 故障前提交一批跨越故障的任务；故障中的提交必须 503（Task 存储或共享限流的 Redis 不可用），
    /// 语句已发出后失败时为带 TaskId 的 504，挂到 handler 期限时为不带 TaskId 的 504（不进对账）。
    pub fn outage(&mut self, store: &Container, fault: Fault<'_>) -> Result<Tally> {
        let scene = format!("C4 {} {}-{}", self.label, fault.name(), store.kind.name());
        let before = self.started()?;
        let mut tasks = self.submit_batch()?;
        let cron = self.emit_before()?;
        fault.inject(store)?;
        let injected = Instant::now();
        let mut worst = Duration::ZERO;
        let mut unconfirmed = Vec::new();
        for (node, plugins, submit, key) in self.probe_rounds(2)? {
            ensure!(
                plugins.unavailable() || (fault.hangs() && plugins.timed_out()),
                "{scene}: /plugins on node {node} while {} is down: {}",
                store.name(),
                plugins.describe()
            );
            self.visits.record(&plugins, node)?;
            worst = worst.max(plugins.elapsed);
            let rejected = submit.unavailable()
                || submit.commit_unknown()
                || (fault.hangs() && submit.timed_out());
            ensure!(
                rejected,
                "{scene}: task submission on node {node}: {}",
                submit.describe()
            );
            worst = worst.max(submit.elapsed);
            let outcome = classify(submit.status, &submit.body);
            if let Submitted::CommitUnknown(candidate) = outcome {
                unconfirmed.push(Unconfirmed {
                    key,
                    path: sleep_path(PROBE_MS),
                    candidate,
                });
            }
        }
        let readiness = bounds::readiness(store.kind);
        let flipped = self.wait_readiness(503, injected, readiness)?;
        self.emit_during(&scene)?;
        self.ensure_alive()?;
        println!(
            "{scene} down max_latency={}ms bound={}ms readyz=503 after={}ms bound={}ms",
            worst.as_millis(),
            bounds::request().as_millis(),
            flipped.as_millis(),
            readiness.as_millis()
        );

        let backlog = fault.retransmit_backlog(injected.elapsed());
        fault.clear(store)?;
        let restored = Instant::now();
        let cron = self.mark_restored(cron)?;
        let recovery = bounds::recovery(store.kind) + backlog;
        self.recover(restored, recovery, &mut tasks)?;
        let recovered = restored.elapsed();
        let resubmitted = self.resubmit_unconfirmed(&unconfirmed, recovery, &mut tasks)?;
        let settle = bounds::tasks(store.kind) + backlog;
        if let Err(error) = self.settle(&tasks, restored, settle) {
            let ids: Vec<&str> = tasks.iter().map(|task| task.id.as_str()).collect();
            let logs = self.cluster.logs();
            let observed = Observed::collect(&self.client, &self.ports(), &logs).map_or_else(
                |error| format!("metrics unavailable: {error:#}"),
                |observed| observed.to_string(),
            );
            return Err(error.context(format!("{}\n  {observed}", store.diagnose(&ids, &scene))));
        }
        let tally = self.resolve_candidates(&unconfirmed, &resubmitted, recovery)?;
        let cron = self
            .cron_recovered(&cron)
            .map_err(|error| error.context(scene.clone()))?;
        let audit = self
            .audit_settled(recovery, settle)
            .map_err(|error| error.context(scene.clone()))?;
        self.ensure_alive()?;
        let executions = self.started()? - before;
        ensure!(
            executions >= tasks.len() as f64,
            "{scene}: {} tasks succeeded but only {executions} executions started",
            tasks.len()
        );
        let observed = Observed::collect(&self.client, &self.ports(), &self.cluster.logs())?;
        ensure!(
            observed.mismatch == 0,
            "{scene}: Redis replies were handed to the wrong call: {observed}"
        );
        println!(
            "{scene} PASS recovered={}ms bound={}ms tasks={} settled={}ms bound={}ms executions={executions} session_skipped={} {tally} {cron} {audit} {observed}",
            recovered.as_millis(),
            recovery.as_millis(),
            tasks.len(),
            restored.elapsed().as_millis(),
            settle.as_millis(),
            self.visits.skipped
        );
        Ok(tally)
    }

    /// 每轮里每个进程的 `/plugins` 与带新键的提交各占一个线程同时发出，hang 场景下的等待互相重叠；
    /// 下一轮在上一轮全部结束后才开始。
    fn probe_rounds(&self, rounds: usize) -> Result<Vec<(usize, Probe, Probe, String)>> {
        let ports = self.ports();
        let client = &self.client;
        let mut outcomes = Vec::new();
        for _ in 0..rounds {
            std::thread::scope(|scope| -> Result<()> {
                let handles: Vec<_> = ports
                    .iter()
                    .map(|&(node, port)| {
                        let key = self.keys.next();
                        let submitted = key.clone();
                        let plugins = scope.spawn(move || client.plugins(port));
                        let submit = scope.spawn(move || client.submit(port, PROBE_MS, &submitted));
                        (node, plugins, submit, key)
                    })
                    .collect();
                for (node, plugins, submit, key) in handles {
                    let plugins = plugins
                        .join()
                        .map_err(|_| anyhow!("probe thread panicked"))?;
                    let submit = submit
                        .join()
                        .map_err(|_| anyhow!("probe thread panicked"))?;
                    outcomes.push((node, plugins, submit, key));
                }
                Ok(())
            })?;
        }
        Ok(outcomes)
    }
}
