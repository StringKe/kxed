use super::protocol::{Command, Reply};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout};

pub struct Node {
    pub pid: u32,
    child: Child,
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
}

impl Node {
    pub fn spawn(
        namespace: &str,
        addresses: &[String],
        index: usize,
        threads: usize,
    ) -> Result<Self, String> {
        let mut child = tokio::process::Command::new(
            std::env::current_exe().map_err(|error| error.to_string())?,
        )
        .args(["--worker", &threads.to_string()])
        .env_clear()
        .env("KXED_DISPATCH_N", addresses.len().to_string())
        .env("KXED_DISPATCH_INDEX", index.to_string())
        .env("KXED_DISPATCH_NAMESPACE", namespace)
        .env("KXED_DISPATCH_GOSSIP", &addresses[index])
        .env(
            "KXED_DISPATCH_SEED",
            if addresses.len() == 1 {
                ""
            } else {
                &addresses[(index + 1) % addresses.len()]
            },
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| error.to_string())?;
        Ok(Self {
            pid: child.id().ok_or("missing worker pid")?,
            input: child.stdin.take().ok_or("missing worker stdin")?,
            output: BufReader::new(child.stdout.take().ok_or("missing worker stdout")?).lines(),
            child,
        })
    }

    pub async fn ready(&mut self) -> Result<(), String> {
        match tokio::time::timeout(Duration::from_secs(30), self.receive())
            .await
            .map_err(|_| "worker startup timeout")??
        {
            Reply::Ready { pid } if pid == self.pid => Ok(()),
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
        if result.is_err() {
            self.child.start_kill().map_err(|error| error.to_string())?;
            tokio::time::timeout(Duration::from_secs(5), self.child.wait())
                .await
                .map_err(|_| "worker kill timeout")?
                .map_err(|error| error.to_string())?;
        }
        result
    }
}
