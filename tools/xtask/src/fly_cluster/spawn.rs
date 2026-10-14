use crate::support;
use crate::support::freeze::stop_outside_write_lock;
use crate::support::ports::Ports;
use crate::support::process::{force_cleanup, stop_cleanly, ChildGuard};
use anyhow::{ensure, Context, Result};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

pub struct Node {
    pub http: u16,
    tcp: u16,
    udp: u16,
    cluster: u16,
    gossip: u16,
    generation: u32,
    child: Option<ChildGuard>,
}

impl Node {
    pub fn running(&self) -> bool {
        self.child.is_some()
    }

    /// 进程已自行退出时返回它的退出状态。
    pub fn exited(&mut self) -> Result<Option<std::process::ExitStatus>> {
        match self.child.as_mut() {
            Some(child) => Ok(child.try_wait()?),
            None => Ok(None),
        }
    }
}

/// 每个进程打开同一个业务库：账户、cookie session、认证记录与订单全集群共享。
pub struct Cluster {
    pub nodes: Vec<Node>,
    binary: PathBuf,
    directory: PathBuf,
    database: String,
    env: Vec<(String, String)>,
}

/// 缺省的业务库：工作目录里的 SQLite 文件，冻结检查按它判断写锁。
pub fn sqlite_url(directory: &Path) -> String {
    format!(
        "sqlite://{}?mode=rwc",
        directory.join("fly-tenant.sqlite").display()
    )
}

impl Cluster {
    /// `database` 是全部进程共用的 `KXED__DATABASE__URL`，本机场景传 [`sqlite_url`]。
    pub fn start(
        binary: &Path,
        directory: &Path,
        count: usize,
        database: String,
        env: Vec<(String, String)>,
    ) -> Result<Self> {
        let mut ports = Ports::new()?;
        let nodes = (0..count)
            .map(|_| {
                Ok(Node {
                    http: ports.tcp()?,
                    tcp: ports.tcp()?,
                    udp: ports.udp()?,
                    cluster: ports.tcp()?,
                    gossip: ports.udp()?,
                    generation: 0,
                    child: None,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        drop(ports);
        let mut cluster = Self {
            nodes,
            binary: binary.to_path_buf(),
            directory: directory.to_path_buf(),
            database,
            env,
        };
        for index in 0..count {
            cluster.launch(index)?;
        }
        Ok(cluster)
    }

    pub fn pid(&self, index: usize) -> Result<u32> {
        self.nodes[index]
            .child
            .as_ref()
            .map(|child| child.id())
            .with_context(|| format!("node {index} is not running"))
    }

    pub fn signal(&self, index: usize, name: &str) -> Result<()> {
        support::run(Command::new("kill").args([name, &self.pid(index)?.to_string()]))
    }

    pub fn freeze(&self, index: usize) -> Result<()> {
        stop_outside_write_lock(self.pid(index)?, &self.database())
    }

    fn database(&self) -> PathBuf {
        self.directory.join("fly-tenant.sqlite")
    }

    /// SIGKILL 之后回收子进程，端口与 SQLite 文件锁随之释放。
    pub fn kill(&mut self, index: usize) -> Result<()> {
        self.signal(index, "-KILL")?;
        if let Some(mut child) = self.nodes[index].child.take() {
            let _ = child.wait();
        }
        Ok(())
    }

    /// 正常停机：SIGTERM 后在停机窗口内以退出码 0 结束才算通过，回收子进程后同端口可以 relaunch。
    pub fn terminate(&mut self, index: usize) -> Result<()> {
        let mut child = self.nodes[index]
            .child
            .take()
            .with_context(|| format!("node {index} is not running"))?;
        stop_cleanly(&mut child, Duration::from_secs(20))
            .with_context(|| format!("node {index} did not drain cleanly on SIGTERM"))
    }

    pub fn relaunch(&mut self, index: usize) -> Result<()> {
        ensure!(
            self.nodes[index].child.is_none(),
            "node {index} is still running"
        );
        self.nodes[index].generation += 1;
        self.launch(index)
    }

    fn launch(&mut self, index: usize) -> Result<()> {
        ensure!(
            self.binary.is_file(),
            "missing fly-tenant binary: {}",
            self.binary.display()
        );
        let node = &self.nodes[index];
        let seeds: Vec<String> = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .map(|(_, other)| format!("127.0.0.1:{}", other.gossip))
            .collect();
        let log = self
            .directory
            .join(format!("node-{index}-{}.log", node.generation));
        let stdout = File::create(&log)?;
        let mut command = Command::new(&self.binary);
        command
            .current_dir(&self.directory)
            .env_clear()
            .env("KXED__DATABASE__URL", &self.database)
            .env(
                "KXED__SERVER__HTTP__BIND",
                format!("127.0.0.1:{}", node.http),
            )
            .env("KXED__SERVER__TCP__BIND", format!("127.0.0.1:{}", node.tcp))
            .env("KXED__SERVER__UDP__BIND", format!("127.0.0.1:{}", node.udp))
            .env(
                "KXED__FABRIC__CLUSTER__BIND",
                format!("127.0.0.1:{}", node.cluster),
            )
            .env(
                "KXED__FABRIC__GOSSIP__BIND",
                format!("127.0.0.1:{}", node.gossip),
            )
            .env("KXED__FABRIC__SEEDS", seeds.join(","))
            .env("KXED__FABRIC__ALLOW_PROCESS_LOCAL", "rate_limit")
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

    /// `about` 与默认 assembly 用同一判定：fly-tenant 没有 Task 声明，沿用的业务库也不该打开成 Task 存储。
    pub fn task_storage(&self) -> Result<String> {
        let mut command = Command::new(&self.binary);
        command
            .current_dir(&self.directory)
            .env_clear()
            .env("KXED__DATABASE__URL", &self.database)
            .args(["about", "--json"]);
        for (key, value) in &self.env {
            command.env(key, value);
        }
        let output = command.output()?;
        ensure!(
            output.status.success(),
            "fly-tenant about failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let about: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        Ok(about["task_storage"]
            .as_str()
            .unwrap_or_default()
            .to_owned())
    }

    /// fly-tenant 没有 Task 声明，默认 assembly 不该在工作目录打开 Task 存储：目录里只允许业务库与日志。
    pub fn unexpected_files(&self) -> Result<Vec<String>> {
        let mut unexpected = Vec::new();
        for entry in std::fs::read_dir(&self.directory)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if !name.starts_with("fly-tenant.sqlite") && !name.ends_with(".log") {
                unexpected.push(name);
            }
        }
        unexpected.sort();
        Ok(unexpected)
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

    pub fn shutdown(&mut self) -> Result<()> {
        for node in &mut self.nodes {
            if let Some(child) = node.child.as_mut() {
                stop_cleanly(child, Duration::from_secs(20))?;
            }
        }
        Ok(())
    }

    pub fn cleanup(&mut self) {
        for node in &mut self.nodes {
            if let Some(child) = node.child.as_mut() {
                force_cleanup(child);
            }
        }
    }
}

/// 服务进程启动只迁移、不写演示数据：起集群前先 `migrate up` 建表，再用 `db seed` 写入种子账户。
pub fn seed(
    binary: &Path,
    directory: &Path,
    database: &str,
    env: &[(String, String)],
) -> Result<()> {
    for args in [&["migrate", "up"][..], &["db", "seed", "--force"][..]] {
        let mut command = Command::new(binary);
        command
            .current_dir(directory)
            .env_clear()
            .env("KXED__DATABASE__URL", database)
            .args(args);
        for (key, value) in env {
            command.env(key, value);
        }
        support::run(&mut command)?;
    }
    Ok(())
}
