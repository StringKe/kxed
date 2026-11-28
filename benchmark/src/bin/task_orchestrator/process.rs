use super::datasource::events::Event;
use super::datasource::handler::Settled;
use super::resources::Sample;
use super::sustained::run::WindowSample;
use super::sustained::{Sustained, Window};
use super::worker::Reply;
use super::workload::Measurement;
use kxed_bench::launch::{Instance, Launcher, HOST_ENV};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{ChildStdin, ChildStdout};

pub struct Spec<'a> {
    pub url: &'a str,
    pub namespace: &'a str,
    pub nodes: usize,
    pub gossip: &'a str,
    pub seed: &'a str,
    pub scheduling_enabled: bool,
    pub ledger: bool,
    pub connect_timeout_ms: Option<u64>,
}

pub struct Node {
    pub pid: u32,
    scheduling_enabled: bool,
    instance: Option<Instance>,
    input: Option<ChildStdin>,
    output: Lines<BufReader<ChildStdout>>,
}

impl Node {
    pub fn spawn(launcher: &Launcher, index: usize, spec: &Spec<'_>) -> Result<Self, String> {
        let mut instance = launcher
            .launch(
                index,
                std::env::current_exe().map_err(|error| error.to_string())?,
            )
            .arg("--worker")
            .env("KXED_BENCH_TASK_DATABASE_URL", spec.url)
            .env("KXED_BENCH_TASK_NAMESPACE", spec.namespace)
            .env("KXED_BENCH_TASK_N", spec.nodes.to_string())
            .env("KXED_BENCH_TASK_GOSSIP", spec.gossip)
            .env("KXED_BENCH_TASK_SEED", spec.seed)
            .env(
                "KXED_BENCH_TASK_SCHEDULING",
                spec.scheduling_enabled.to_string(),
            )
            .env(
                "KXED_BENCH_TASK_POLL_INTERVAL_MS",
                super::worker::poll_interval_millis()?.to_string(),
            )
            .env("KXED_BENCH_TASK_EMIT", super::worker::emit_mode()?)
            .env(super::datasource::LEDGER_ENV, spec.ledger.to_string())
            .env(
                super::datasource::CONNECT_TIMEOUT_ENV,
                spec.connect_timeout_ms
                    .map(|millis| format!("{millis}ms"))
                    .unwrap_or_default(),
            )
            .env(HOST_ENV, launcher.host(index)?.to_string())
            .stdio(Stdio::piped(), Stdio::piped(), Stdio::inherit())
            .spawn()?;
        Ok(Self {
            pid: instance.id().ok_or("worker omitted its process id")?,
            scheduling_enabled: spec.scheduling_enabled,
            input: Some(instance.stdin().ok_or("worker omitted stdin pipe")?),
            output: BufReader::new(instance.stdout().ok_or("worker omitted stdout pipe")?).lines(),
            instance: Some(instance),
        })
    }

    pub async fn ready(&mut self) -> Result<String, String> {
        let reply = tokio::time::timeout(Duration::from_secs(30), self.receive())
            .await
            .map_err(|_| "worker startup exceeded 30s")??;
        match reply {
            Reply::Ready {
                pid,
                seed,
                storage_poll_interval_millis,
                scheduling_enabled,
            } if scheduling_enabled == self.scheduling_enabled
                && storage_poll_interval_millis == super::worker::poll_interval_millis()? =>
            {
                self.pid = self
                    .instance
                    .as_mut()
                    .ok_or("worker already reaped")?
                    .identify(pid)
                    .map_err(|_| "worker did not identify its own App process")?;
                Ok(seed)
            }
            _ => Err("worker did not identify its own App process".into()),
        }
    }

    pub async fn converged(&mut self, nodes: usize) -> Result<bool, String> {
        let (live, sessions) = self.cluster().await?;
        Ok(live == nodes && sessions == nodes - 1)
    }

    /// 本进程看到的存活成员数与对端 session 数。
    pub async fn cluster(&mut self) -> Result<(usize, usize), String> {
        match self.exchange("cluster", Duration::from_secs(5)).await? {
            Reply::Cluster { live, sessions } => Ok((live, sessions)),
            _ => Err("worker omitted cluster status".into()),
        }
    }

    pub async fn sample(&mut self) -> Result<Sample, String> {
        match self.exchange("sample", Duration::from_secs(10)).await? {
            Reply::Sample(sample) if sample.process.pid == self.pid => Ok(sample),
            _ => Err("worker omitted its resource sample".into()),
        }
    }

    pub async fn measure(&mut self, mode: &str) -> Result<Measurement, String> {
        match self.exchange(mode, Duration::from_secs(180)).await? {
            Reply::Measured(measurement) => Ok(measurement),
            _ => Err("worker omitted completed Task measurements".into()),
        }
    }

    pub async fn schedule_cpu(&mut self, window: &Window) -> Result<(), String> {
        let command = format!("cpu_window {} {}", window.open_ms(), window.close_ms());
        match self.exchange(&command, Duration::from_secs(5)).await? {
            Reply::Scheduled => Ok(()),
            _ => Err("worker did not schedule its CPU window".into()),
        }
    }

    pub async fn cpu_window(&mut self) -> Result<(WindowSample, WindowSample), String> {
        match self
            .exchange("cpu_window_result", Duration::from_secs(10))
            .await?
        {
            Reply::CpuWindow { before, after }
                if before.process.pid == self.pid && after.process.pid == self.pid =>
            {
                Ok((before, after))
            }
            _ => Err("worker omitted its CPU window".into()),
        }
    }

    pub async fn sustain(&mut self, mode: &str, window: &Window) -> Result<Sustained, String> {
        let budget = Duration::from_millis(window.warmup_ms + window.window_ms);
        match self
            .exchange(&window.command(mode), budget + Duration::from_secs(180))
            .await?
        {
            Reply::Sustained(measurement) => Ok(measurement),
            _ => Err("worker omitted sustained Task measurements".into()),
        }
    }

    /// `write` 为假的 Task 不写账本，只用来让终态提交在切断期间发出。
    pub async fn ledger_submit(
        &mut self,
        count: u64,
        hold_ms: u64,
        write: bool,
    ) -> Result<Vec<String>, String> {
        let command = format!("ledger_submit {count} {hold_ms} {write}");
        match self.exchange(&command, Duration::from_secs(30)).await? {
            Reply::LedgerSubmitted(ids) if ids.len() as u64 == count => Ok(ids),
            _ => Err("worker omitted submitted ledger Task ids".into()),
        }
    }

    pub async fn ledger_events(&mut self) -> Result<Vec<Event>, String> {
        match self
            .exchange("ledger_events", Duration::from_secs(5))
            .await?
        {
            Reply::LedgerEvents(events) => Ok(events),
            _ => Err("worker omitted its ledger handler events".into()),
        }
    }

    /// 结果等待包含接管：租期到期、接管方重跑整段 handler 再提交终态。
    pub async fn ledger_outcomes(&mut self, ids: &[String]) -> Result<Vec<Settled>, String> {
        let command = format!("ledger_outcomes {}", ids.join(" "));
        match self.exchange(&command, Duration::from_secs(120)).await? {
            Reply::LedgerOutcomes(settled) if settled.len() == ids.len() => Ok(settled),
            _ => Err("worker omitted ledger Task outcomes".into()),
        }
    }

    pub async fn storage_errors(&mut self) -> Result<Vec<(String, u64)>, String> {
        match self
            .exchange("storage_errors", Duration::from_secs(5))
            .await?
        {
            Reply::StorageErrors(errors) => Ok(errors),
            _ => Err("worker omitted its storage error counters".into()),
        }
    }

    pub async fn stop(&mut self) -> Result<(), String> {
        let graceful = self.stop_gracefully().await;
        if let Err(first) = graceful {
            return match self.force_reap().await {
                Ok(()) => Err(first),
                Err(second) => Err(format!("{first}; {second}")),
            };
        }
        Ok(())
    }

    pub fn reaped(&self) -> bool {
        self.instance.is_none()
    }

    async fn stop_gracefully(&mut self) -> Result<(), String> {
        if let Some(status) = self
            .instance
            .as_mut()
            .ok_or("worker already reaped")?
            .try_wait()
            .map_err(|error| error.to_string())?
        {
            self.instance = None;
            return Err(format!(
                "worker {} exited before shutdown: {status}",
                self.pid
            ));
        }
        if !matches!(
            self.exchange("stop", Duration::from_secs(15)).await?,
            Reply::Stopped
        ) {
            return Err("worker did not confirm App shutdown".into());
        }
        self.input.take();
        let status = tokio::time::timeout(
            Duration::from_secs(5),
            self.instance
                .as_mut()
                .ok_or("worker already reaped")?
                .wait(),
        )
        .await
        .map_err(|_| "worker exit exceeded 5s")?
        .map_err(|error| error.to_string())?;
        self.instance = None;
        if status.success() {
            Ok(())
        } else {
            Err(format!("worker {} shutdown: {status}", self.pid))
        }
    }

    async fn force_reap(&mut self) -> Result<(), String> {
        let Some(instance) = self.instance.as_mut() else {
            return Ok(());
        };
        let _ = instance.start_kill();
        tokio::time::timeout(Duration::from_secs(5), instance.wait())
            .await
            .map_err(|_| format!("worker {} could not be reaped", self.pid))?
            .map_err(|error| error.to_string())?;
        self.instance = None;
        Ok(())
    }

    async fn exchange(&mut self, command: &str, timeout: Duration) -> Result<Reply, String> {
        tokio::time::timeout(timeout, async {
            self.input
                .as_mut()
                .ok_or("worker stdin is closed")?
                .write_all(format!("{command}\n").as_bytes())
                .await
                .map_err(|error| error.to_string())?;
            self.receive().await
        })
        .await
        .map_err(|_| format!("worker {} timed out during {command}", self.pid))?
    }

    async fn receive(&mut self) -> Result<Reply, String> {
        let line = self
            .output
            .next_line()
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("worker {} closed its reply pipe", self.pid))?;
        kxed::serde_json::from_str(&line)
            .map_err(|error| format!("worker {} reply: {error}", self.pid))
    }
}
