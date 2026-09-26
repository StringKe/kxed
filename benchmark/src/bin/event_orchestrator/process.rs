use super::observation::{Counts, Report};
use super::worker::{Command, Reply};
use kxed_bench::launch::{Instance, Launcher, HOST_ENV};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{ChildStdin, ChildStdout};

pub struct Node {
    pub pid: u32,
    child: Option<Instance>,
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
}

impl Node {
    pub fn spawn(
        launcher: &Launcher,
        index: usize,
        namespace: &str,
        count: usize,
        gossip: &str,
        seed: &str,
    ) -> Result<Self, String> {
        let mut child = launcher
            .launch(
                index,
                std::env::current_exe().map_err(|error| error.to_string())?,
            )
            .arg("--worker")
            .env("KXED_EVENT_BENCH_NAMESPACE", namespace)
            .env("KXED_EVENT_BENCH_N", count.to_string())
            .env("KXED_EVENT_BENCH_GOSSIP", gossip)
            .env("KXED_EVENT_BENCH_SEED", seed)
            .env(HOST_ENV, launcher.host(index)?.to_string())
            .stdio(Stdio::piped(), Stdio::piped(), Stdio::inherit())
            .spawn()?;
        Ok(Self {
            pid: child.id().ok_or("missing Event worker pid")?,
            input: child.stdin().ok_or("missing worker stdin")?,
            output: BufReader::new(child.stdout().ok_or("missing worker stdout")?).lines(),
            child: Some(child),
        })
    }

    pub async fn ready(&mut self, gossip: &str) -> Result<(), String> {
        match tokio::time::timeout(Duration::from_secs(30), self.receive())
            .await
            .map_err(|_| "Event startup timeout")??
        {
            Reply::Ready {
                pid,
                gossip: actual,
            } if gossip == actual => {
                let child = self.child.as_mut().ok_or("Event worker already reaped")?;
                self.pid = child
                    .identify(pid)
                    .map_err(|error| format!("invalid Event worker identity: {error}"))?;
                Ok(())
            }
            reply => Err(format!("invalid Event worker identity: {reply:?}")),
        }
    }

    pub async fn converged(&mut self, pids: &[u32]) -> Result<bool, String> {
        match self.request(&Command::Cluster).await? {
            Reply::Cluster {
                live,
                sessions,
                ready_senders,
            } => Ok(live == pids.len()
                && sessions == pids.len() - 1
                && pids.iter().all(|pid| ready_senders.contains(pid))),
            reply => Err(format!("invalid cluster reply: {reply:?}")),
        }
    }

    pub async fn ok(&mut self, command: &Command) -> Result<(), String> {
        match self.request(command).await? {
            Reply::Ok => Ok(()),
            reply => Err(format!("unexpected control reply: {reply:?}")),
        }
    }

    pub async fn state(&mut self, command: &Command) -> Result<Counts, String> {
        match self.request(command).await? {
            Reply::State(state) => Ok(state),
            reply => Err(format!("missing listener counters: {reply:?}")),
        }
    }

    pub async fn report(&mut self) -> Result<Report, String> {
        match self.request(&Command::Report).await? {
            Reply::Report(report) => Ok(report),
            reply => Err(format!("missing Event report: {reply:?}")),
        }
    }

    pub async fn publish(&mut self, command: &Command) -> Result<(u32, u32), String> {
        match self.request(command).await? {
            Reply::Published { accepted, rejected } => Ok((accepted, rejected)),
            reply => Err(format!("missing publish result: {reply:?}")),
        }
    }

    pub async fn stop(&mut self) -> Result<Option<Report>, String> {
        if self.child.is_none() {
            return Ok(None);
        }
        let result = async {
            let report = match self.request(&Command::Stop).await? {
                Reply::Stopped(report) => report,
                reply => return Err(format!("missing Event shutdown confirmation: {reply:?}")),
            };
            let status = tokio::time::timeout(
                Duration::from_secs(5),
                self.child.as_mut().expect("live child").wait(),
            )
            .await
            .map_err(|_| "Event worker exit timeout")?
            .map_err(|error| error.to_string())?;
            self.child = None;
            if !status.success() {
                return Err(format!("Event worker {} exit: {status}", self.pid));
            }
            Ok(Some(report))
        }
        .await;
        match result {
            Err(first) => match self.kill().await {
                Ok(()) => Err(first),
                Err(second) => Err(format!("{first}; {second}")),
            },
            ok => ok,
        }
    }

    pub async fn kill(&mut self) -> Result<(), String> {
        if let Some(child) = self.child.as_mut() {
            child.start_kill()?;
            tokio::time::timeout(Duration::from_secs(5), child.wait())
                .await
                .map_err(|_| "Event worker kill timeout")?
                .map_err(|error| error.to_string())?;
            self.child = None;
        }
        Ok(())
    }

    async fn request(&mut self, command: &Command) -> Result<Reply, String> {
        tokio::time::timeout(Duration::from_secs(20), async {
            let mut data = kxed::serde_json::to_vec(command).map_err(|error| error.to_string())?;
            data.push(b'\n');
            self.input
                .write_all(&data)
                .await
                .map_err(|error| error.to_string())?;
            self.receive().await
        })
        .await
        .map_err(|_| format!("Event worker {} control timeout: {command:?}", self.pid))?
    }

    async fn receive(&mut self) -> Result<Reply, String> {
        let line = self
            .output
            .next_line()
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("Event worker {} closed its reply pipe", self.pid))?;
        kxed::serde_json::from_str(&line)
            .map_err(|error| format!("Event worker {} reply: {error}", self.pid))
    }
}
