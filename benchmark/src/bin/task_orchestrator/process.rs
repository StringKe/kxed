use super::resources::Sample;
use super::worker::Reply;
use super::workload::Measurement;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

pub struct Node {
    pub pid: u32,
    scheduling_enabled: bool,
    child: Option<Child>,
    input: Option<ChildStdin>,
    output: Lines<BufReader<ChildStdout>>,
}

impl Node {
    pub fn spawn(
        url: &str,
        namespace: &str,
        nodes: usize,
        gossip: &str,
        seed: &str,
        scheduling_enabled: bool,
    ) -> Result<Self, String> {
        let mut child = Command::new(std::env::current_exe().map_err(|error| error.to_string())?)
            .arg("--worker")
            .env_clear()
            .env("KXED_TASK_BENCH_DATABASE_URL", url)
            .env("KXED_TASK_BENCH_NAMESPACE", namespace)
            .env("KXED_TASK_BENCH_N", nodes.to_string())
            .env("KXED_TASK_BENCH_GOSSIP", gossip)
            .env("KXED_TASK_BENCH_SEED", seed)
            .env("KXED_TASK_BENCH_SCHEDULING", scheduling_enabled.to_string())
            .env(
                "KXED_TASK_BENCH_POLL_INTERVAL_MS",
                super::worker::poll_interval_millis()?.to_string(),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            pid: child.id().ok_or("worker omitted its process id")?,
            scheduling_enabled,
            input: Some(child.stdin.take().ok_or("worker omitted stdin pipe")?),
            output: BufReader::new(child.stdout.take().ok_or("worker omitted stdout pipe")?)
                .lines(),
            child: Some(child),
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
            } if pid == self.pid
                && scheduling_enabled == self.scheduling_enabled
                && storage_poll_interval_millis == super::worker::poll_interval_millis()? =>
            {
                Ok(seed)
            }
            _ => Err("worker did not identify its own App process".into()),
        }
    }

    pub async fn converged(&mut self, nodes: usize) -> Result<bool, String> {
        match self.exchange("cluster", Duration::from_secs(5)).await? {
            Reply::Cluster { live, sessions } => Ok(live == nodes && sessions == nodes - 1),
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
        self.child.is_none()
    }

    async fn stop_gracefully(&mut self) -> Result<(), String> {
        if let Some(status) = self
            .child
            .as_mut()
            .ok_or("worker already reaped")?
            .try_wait()
            .map_err(|error| error.to_string())?
        {
            self.child = None;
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
            self.child.as_mut().ok_or("worker already reaped")?.wait(),
        )
        .await
        .map_err(|_| "worker exit exceeded 5s")?
        .map_err(|error| error.to_string())?;
        self.child = None;
        if status.success() {
            Ok(())
        } else {
            Err(format!("worker {} shutdown: {status}", self.pid))
        }
    }

    async fn force_reap(&mut self) -> Result<(), String> {
        let Some(child) = self.child.as_mut() else {
            return Ok(());
        };
        let _ = child.start_kill();
        tokio::time::timeout(Duration::from_secs(5), child.wait())
            .await
            .map_err(|_| format!("worker {} could not be reaped", self.pid))?
            .map_err(|error| error.to_string())?;
        self.child = None;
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
