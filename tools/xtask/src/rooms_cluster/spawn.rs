use crate::support::config_layer::{FULL_BACKEND_PROCESS_LOCAL, PROCESS_LOCAL_KEY};
use crate::support::ports::Ports;
use crate::support::process::{force_cleanup, ChildGuard};
use anyhow::{ensure, Context, Result};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct Node {
    pub index: usize,
    pub http: u16,
    pub tcp: u16,
    pub udp: u16,
    cluster: u16,
    gossip: u16,
    generation: u32,
    child: Option<ChildGuard>,
    /// 已发 SIGSTOP 未发 SIGCONT：进程仍在，但不接请求，投递与读取都绕开它。
    pub frozen: bool,
}

impl Node {
    pub fn serving(&self) -> bool {
        self.child.is_some() && !self.frozen
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(|child| child.id())
    }

    pub fn is_running(&self) -> bool {
        self.child.is_some()
    }

    pub fn forget(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.wait();
        }
    }

    pub fn child(&mut self) -> Option<&mut ChildGuard> {
        self.child.as_mut()
    }
}

/// 一组 full-backend 进程共用的启动参数：同一份 JWT 与 cookie 密钥，默认共用一个 SQLite Task 库；
/// `env` 最后写入，同名键覆盖这里的默认值。
pub struct Cluster {
    pub nodes: Vec<Node>,
    binary: PathBuf,
    directory: PathBuf,
    env: Vec<(String, String)>,
}

impl Cluster {
    pub fn start(
        binary: &Path,
        directory: &Path,
        count: usize,
        env: Vec<(String, String)>,
    ) -> Result<Self> {
        let mut ports = Ports::new()?;
        let nodes = (0..count)
            .map(|index| {
                Ok(Node {
                    index,
                    http: ports.tcp()?,
                    tcp: ports.tcp()?,
                    udp: ports.udp()?,
                    cluster: ports.tcp()?,
                    gossip: ports.udp()?,
                    generation: 0,
                    child: None,
                    frozen: false,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        drop(ports);
        let mut cluster = Self {
            nodes,
            binary: binary.to_path_buf(),
            directory: directory.to_path_buf(),
            env,
        };
        for index in 0..count {
            cluster.launch(index)?;
        }
        Ok(cluster)
    }

    /// 以同样的端口与种子重新拉起一个已退出的进程。
    pub fn relaunch(&mut self, index: usize) -> Result<()> {
        ensure!(
            !self.nodes[index].is_running(),
            "node {index} is still running"
        );
        self.nodes[index].generation += 1;
        self.launch(index)
    }

    fn launch(&mut self, index: usize) -> Result<()> {
        ensure!(
            self.binary.is_file(),
            "missing full-backend binary: {}",
            self.binary.display()
        );
        let node = &self.nodes[index];
        let seeds: Vec<String> = self
            .nodes
            .iter()
            .filter(|other| other.index != index)
            .map(|other| format!("127.0.0.1:{}", other.gossip))
            .collect();
        let log = self
            .directory
            .join(format!("node-{index}-{}.log", node.generation));
        let stdout = File::create(&log)?;
        let storage = format!("sqlite://{}?mode=rwc", self.database().display());
        let mut command = Command::new(&self.binary);
        command
            .current_dir(&self.directory)
            .env_clear()
            .env("KXED__TASKS__STORAGE__URL", storage)
            .env("KXED__TASKS__STORAGE__LEASE_DURATION", "3s")
            .env("KXED__TASKS__STORAGE__POLL_INTERVAL", "50ms")
            .env(PROCESS_LOCAL_KEY, FULL_BACKEND_PROCESS_LOCAL)
            .env(
                "KXED__SERVER__HTTP__BIND",
                format!("127.0.0.1:{}", node.http),
            )
            .env(
                "KXED__SERVER__TCP__LISTENERS__MAIN__BIND",
                format!("127.0.0.1:{}", node.tcp),
            )
            .env(
                "KXED__SERVER__UDP__LISTENERS__MAIN__BIND",
                format!("127.0.0.1:{}", node.udp),
            )
            .env(
                "KXED__FABRIC__CLUSTER__BIND",
                format!("127.0.0.1:{}", node.cluster),
            )
            .env(
                "KXED__FABRIC__GOSSIP__BIND",
                format!("127.0.0.1:{}", node.gossip),
            )
            .env("KXED__FABRIC__SEEDS", seeds.join(","))
            .env(
                "KXED__FABRIC__PLACEMENT__QUORUM",
                (self.nodes.len() / 2 + 1).to_string(),
            )
            .stdout(Stdio::from(stdout.try_clone()?))
            .stderr(Stdio::from(stdout));
        for (key, value) in &self.env {
            command.env(key, value);
        }
        let child = command
            .spawn()
            .with_context(|| format!("could not launch {}", self.binary.display()))?;
        self.nodes[index].child = Some(ChildGuard::new(child));
        Ok(())
    }

    pub fn database(&self) -> PathBuf {
        self.directory.join("tasks.sqlite")
    }

    pub fn logs(&self) -> Vec<PathBuf> {
        let mut logs: Vec<PathBuf> = std::fs::read_dir(&self.directory)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                    .filter(|path| path.extension().is_some_and(|extension| extension == "log"))
                    .collect()
            })
            .unwrap_or_default();
        logs.sort();
        logs
    }

    pub fn cleanup(&mut self) {
        for node in &mut self.nodes {
            if let Some(child) = node.child.as_mut() {
                force_cleanup(child);
            }
        }
    }
}
