use super::protocol::{Command, Reply};
use kxed_bench::launch::{Instance, Launcher, HOST_ENV};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{ChildStdin, ChildStdout};

pub struct Node {
    pub pid: u32,
    child: Instance,
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
}

impl Node {
    pub fn spawn(
        launcher: &Launcher,
        namespace: &str,
        addresses: &[String],
        index: usize,
        threads: usize,
        settings: &[(&str, String)],
    ) -> Result<Self, String> {
        let seed = if addresses.len() == 1 {
            ""
        } else {
            &addresses[(index + 1) % addresses.len()]
        };
        let mut launch = launcher.launch(
            index,
            std::env::current_exe().map_err(|error| error.to_string())?,
        );
        for (key, value) in settings {
            launch = launch.env(key, value);
        }
        let mut child = launch
            .arg("--worker")
            .arg(threads.to_string())
            .env("KXED_BENCH_DISPATCH_N", addresses.len().to_string())
            .env("KXED_BENCH_DISPATCH_INDEX", index.to_string())
            .env("KXED_BENCH_DISPATCH_NAMESPACE", namespace)
            .env("KXED_BENCH_DISPATCH_GOSSIP", &addresses[index])
            .env("KXED_BENCH_DISPATCH_SEED", seed)
            .env(HOST_ENV, launcher.host(index)?.to_string())
            .stdio(Stdio::piped(), Stdio::piped(), Stdio::inherit())
            .spawn()?;
        Ok(Self {
            pid: child.id().ok_or("missing worker pid")?,
            input: child.stdin().ok_or("missing worker stdin")?,
            output: BufReader::new(child.stdout().ok_or("missing worker stdout")?).lines(),
            child,
        })
    }

    pub async fn ready(&mut self) -> Result<(), String> {
        match tokio::time::timeout(Duration::from_secs(30), self.receive())
            .await
            .map_err(|_| "worker startup timeout")??
        {
            Reply::Ready { pid } => {
                self.pid = self
                    .child
                    .identify(pid)
                    .map_err(|error| format!("invalid worker identity: {error}"))?;
                Ok(())
            }
            reply => Err(format!("invalid worker identity: {reply:?}")),
        }
    }

    pub async fn request(&mut self, command: &Command) -> Result<Reply, String> {
        tokio::time::timeout(Duration::from_secs(30), async {
            let mut data = kxed::serde_json::to_vec(command).map_err(|error| error.to_string())?;
            data.push(b'\n');
            self.input
                .write_all(&data)
                .await
                .map_err(|error| error.to_string())?;
            self.receive().await
        })
        .await
        .map_err(|_| format!("worker {} control timeout: {command:?}", self.pid))?
    }

    async fn receive(&mut self) -> Result<Reply, String> {
        let line = self
            .output
            .next_line()
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("worker {} disconnected", self.pid))?;
        kxed::serde_json::from_str(&line)
            .map_err(|error| format!("worker {} reply: {error}", self.pid))
    }

    pub async fn stop(&mut self) -> Result<(), String> {
        let result = async {
            if !matches!(self.request(&Command::Stop).await?, Reply::Stopped) {
                return Err("worker omitted shutdown confirmation".into());
            }
            let status = tokio::time::timeout(Duration::from_secs(5), self.child.wait())
                .await
                .map_err(|_| "worker exit timeout")?
                .map_err(|error| error.to_string())?;
            if status.success() {
                Ok(())
            } else {
                Err(format!("worker exit: {status}"))
            }
        }
        .await;
        match result {
            Err(first) => match self.force_kill().await {
                Ok(()) => Err(first),
                Err(second) => Err(format!("{first}; {second}")),
            },
            ok => ok,
        }
    }

    /// 回收被 SIGKILL 的进程，退出状态必须是被信号结束而不是自己退出。
    pub async fn reap_killed(&mut self) -> Result<(), String> {
        let status = tokio::time::timeout(Duration::from_secs(5), self.child.wait())
            .await
            .map_err(|_| format!("killed worker {} did not exit", self.pid))?
            .map_err(|error| error.to_string())?;
        if status.success() {
            return Err(format!("killed worker {} exited cleanly", self.pid));
        }
        Ok(())
    }

    async fn force_kill(&mut self) -> Result<(), String> {
        self.child.start_kill().map_err(|error| error.to_string())?;
        tokio::time::timeout(Duration::from_secs(5), self.child.wait())
            .await
            .map_err(|_| "worker kill timeout")?
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}
