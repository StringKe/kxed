use kxed_bench::launch::{Instance, Launcher};
use kxed_bench::{epoch_ms, read_control_file, BenchCommand, NodeStatus};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::{Duration, Instant};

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
    pub(super) fn new(root: &Path) -> Result<Self, String> {
        let path = root.join(format!(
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
    child: Option<Instance>,
    announce: PathBuf,
    status: PathBuf,
    command: PathBuf,
    stderr: PathBuf,
}

impl NodeProcess {
    /// 临时目录在编排结束时删除，异常退出的原因只能随错误信息带出。
    pub(super) fn stderr_tail(&self) -> String {
        let text = std::fs::read_to_string(&self.stderr).unwrap_or_default();
        let lines: Vec<&str> = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        lines[lines.len().saturating_sub(8)..].join(" | ")
    }

    /// 发信号用的 node PID；docker 模式在读到 announce 里的自报 PID 之前为空。
    pub(super) fn id(&self) -> Option<u32> {
        self.child.as_ref().and_then(Instance::worker_pid)
    }

    pub(super) fn identify(&mut self, pid: u32) -> Result<(), String> {
        let child = self.child.as_mut().ok_or("node was already reaped")?;
        child.identify(pid).map(|_| ())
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
                Err(format!(
                    "node exited early with {status}; stderr: {}",
                    self.stderr_tail()
                ))
            }
        }
    }

    pub(super) async fn kill(&mut self) -> Result<ExitStatus, String> {
        let mut child = self
            .child
            .take()
            .ok_or_else(|| "node already stopped".to_string())?;
        child.start_kill()?;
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

pub(super) struct NodeSpec<'a> {
    pub bin: &'a Path,
    pub temp: &'a Path,
    pub seed: &'a str,
    pub cluster_id: &'a str,
    pub quorum: usize,
    pub psk: Option<&'a str>,
}

/// `slot` 选择实例放置，`index` 命名本进程的控制文件；先后运行的进程可以共用一个 slot。
pub(super) fn spawn_node(
    launcher: &Launcher,
    slot: usize,
    index: usize,
    spec: &NodeSpec<'_>,
) -> Result<NodeProcess, String> {
    let announce = spec.temp.join(format!("node-{index}.announce"));
    let status = spec.temp.join(format!("node-{index}.status"));
    let command = spec.temp.join(format!("node-{index}.command"));
    let stderr = spec.temp.join(format!("node-{index}.stderr"));
    let stderr_file = std::fs::File::create(&stderr).map_err(|error| error.to_string())?;
    let ephemeral = format!("{}:0", launcher.host(slot)?);
    let mut launch = launcher.launch(slot, spec.bin).inherit_env();
    if let Some(psk) = spec.psk {
        launch = launch.env("KXED__FABRIC__PSK", psk);
    }
    let child = launch
        .env("KXED__FABRIC__CLUSTER__BIND", ephemeral.as_str())
        .env("KXED__FABRIC__GOSSIP__BIND", ephemeral.as_str())
        .env("KXED__FABRIC__CLUSTER__ADVERTISE", ephemeral.as_str())
        .env("KXED__FABRIC__GOSSIP__ADVERTISE", ephemeral.as_str())
        .env("KXED__FABRIC__SEEDS", spec.seed)
        .env("KXED__FABRIC__PLACEMENT__QUORUM", spec.quorum.to_string())
        .env("KXED__FABRIC__CLUSTER_ID", spec.cluster_id)
        .env("KXED_ANNOUNCE", &announce)
        .env("KXED_STATUS", &status)
        .env("KXED_COMMAND", &command)
        .stdio(Stdio::null(), Stdio::null(), Stdio::from(stderr_file))
        .spawn()?;
    Ok(NodeProcess {
        child: Some(child),
        announce,
        status,
        command,
        stderr,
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
    kxed_bench::launch::signal(pid, signal)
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
                Some(status) => {
                    return Err(format!(
                        "node shutdown exit {status}; stderr: {}",
                        node.stderr_tail()
                    ))
                }
            }
        }
        if running == 0 {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Err("O6 nodes did not exit cleanly before deadline".into())
}
