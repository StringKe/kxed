use kxed_bench::{epoch_ms, read_control_file, BenchCommand, NodeStatus};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::{Duration, Instant};
use tokio::process::{Child, Command};

pub(super) fn node_bin() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("KXED_NODE_BIN") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!("KXED_NODE_BIN does not exist: {}", path.display()));
    }
    let mut path = std::env::current_exe().map_err(|error| error.to_string())?;
    path.pop();
    path.push("kxed-node");
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!(
            "missing {}; build `cargo build --locked --release -p kxed-bench --bins`",
            path.display()
        ))
    }
}

pub(super) struct TempWorkspace {
    path: PathBuf,
}

impl TempWorkspace {
    pub(super) fn new() -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!(
            "kxed-orchestrator-{}-{}",
            std::process::id(),
            epoch_ms()
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        Ok(Self { path })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

pub(super) struct NodeProcess {
    child: Option<Child>,
    announce: PathBuf,
    status: PathBuf,
    command: PathBuf,
}

impl NodeProcess {
    pub(super) fn id(&self) -> Option<u32> {
        self.child.as_ref().and_then(Child::id)
    }

    pub(super) fn announce(&self) -> &Path {
        &self.announce
    }

    pub(super) fn status(&self) -> Option<NodeStatus> {
        NodeStatus::decode(&read_control_file(&self.status)?)
    }

    pub(super) fn ensure_running(&mut self) -> Result<(), String> {
        let Some(child) = self.child.as_mut() else {
            return Err("node was already reaped".into());
        };
        match child.try_wait().map_err(|error| error.to_string())? {
            None => Ok(()),
            Some(status) => {
                self.child = None;
                Err(format!("node exited early with {status}"))
            }
        }
    }

    pub(super) async fn kill(&mut self) -> Result<ExitStatus, String> {
        let mut child = self
            .child
            .take()
            .ok_or_else(|| "node already stopped".to_string())?;
        child.start_kill().map_err(|error| error.to_string())?;
        child.wait().await.map_err(|error| error.to_string())
    }
}

impl Drop for NodeProcess {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.start_kill();
        }
    }
}

pub(super) fn spawn_node(
    bin: &Path,
    temp: &Path,
    index: usize,
    seed: &str,
    cluster_id: &str,
    quorum: usize,
) -> Result<NodeProcess, String> {
    let announce = temp.join(format!("node-{index}.announce"));
    let status = temp.join(format!("node-{index}.status"));
    let command = temp.join(format!("node-{index}.command"));
    let child = Command::new(bin)
        .env("KXED__FABRIC__CLUSTER__BIND", "127.0.0.1:0")
        .env("KXED__FABRIC__GOSSIP__BIND", "127.0.0.1:0")
        .env("KXED__FABRIC__CLUSTER__ADVERTISE", "127.0.0.1:0")
        .env("KXED__FABRIC__GOSSIP__ADVERTISE", "127.0.0.1:0")
        .env("KXED__FABRIC__SEEDS", seed)
        .env("KXED__FABRIC__PLACEMENT__QUORUM", quorum.to_string())
        .env("KXED__FABRIC__CLUSTER_ID", cluster_id)
        .env("KXED_ANNOUNCE", &announce)
        .env("KXED_STATUS", &status)
        .env("KXED_COMMAND", &command)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())?;
    Ok(NodeProcess {
        child: Some(child),
        announce,
        status,
        command,
    })
}

pub(super) fn write_command(node: &NodeProcess, command: &BenchCommand) -> Result<(), String> {
    let name = node
        .command
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    let temp = node.command.with_file_name(format!("{name}.tmp"));
    std::fs::write(&temp, command.encode()).map_err(|error| error.to_string())?;
    std::fs::rename(temp, &node.command).map_err(|error| error.to_string())
}

pub(super) async fn signal(pid: u32, signal: &str) -> Result<(), String> {
    let status = Command::new("kill")
        .arg(signal)
        .arg(pid.to_string())
        .status()
        .await
        .map_err(|error| error.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("kill {signal} {pid} exited {status}"))
    }
}

pub(super) async fn wait_clean_exit(
    nodes: &mut [NodeProcess],
    timeout: Duration,
) -> Result<(), String> {
    let started = Instant::now();
    while started.elapsed() <= timeout {
        let mut running = 0usize;
        for node in nodes.iter_mut() {
            let Some(child) = node.child.as_mut() else {
                continue;
            };
            match child.try_wait().map_err(|error| error.to_string())? {
                None => running += 1,
                Some(status) if status.success() => node.child = None,
                Some(status) => return Err(format!("node shutdown exit {status}")),
            }
        }
        if running == 0 {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Err("O6 nodes did not exit cleanly before deadline".into())
}
