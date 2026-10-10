//! 多进程测试：同一个应用 binary 起 N 个进程组成集群，全部监听绑定 `127.0.0.1:0`，
//! 实际端口从每个进程就绪后写出的 `server.addr_file` 读回，不预先挑选空闲端口。

use super::freeze;
use crate::app::AddrFile;
use std::fs::OpenOptions;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const READY_TIMEOUT: Duration = kxed_core::testing::EVENT_LIMIT;
const POLL: Duration = Duration::from_millis(50);
const EXPECTED_NODES: &str = "KXED__FABRIC__PLACEMENT__EXPECTED_NODES";
const TASKS_URL: &str = "KXED__TASKS__STORAGE__URL";

pub struct TestClusterBuilder {
    binary: PathBuf,
    nodes: usize,
    env: Vec<(String, String)>,
}

impl TestClusterBuilder {
    pub fn nodes(mut self, nodes: usize) -> Self {
        self.nodes = nodes;
        self
    }

    /// 传给每个节点的环境变量，覆盖框架给的默认值（监听地址、seeds、共享 SQLite Task 存储）。
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// 依次启动节点，每个节点就绪（地址文件写出）后再启动下一个，后启动的节点以已就绪节点为 seeds。
    /// 第一个节点启动时还没有可用的 seed，只能按单进程起；其余节点就绪后再以它们为 seeds 重启它，
    /// 全部节点最终都带 seeds 与同一个 `expected_nodes` 推出的 quorum。
    pub async fn start(self) -> io::Result<TestCluster> {
        let mut cluster = TestCluster {
            directory: tempfile::tempdir()?,
            binary: self.binary,
            env: self.env,
            nodes: (0..self.nodes).map(|_| None).collect(),
        };
        for index in 0..self.nodes {
            cluster.launch(index).await?;
        }
        if self.nodes > 1 {
            cluster.restart(0).await?;
        }
        Ok(cluster)
    }
}

struct Node {
    child: Child,
    addrs: AddrFile,
}

/// 结束时（含 panic 展开）对仍在运行的节点发 SIGKILL，不留下孤儿进程。
pub struct TestCluster {
    directory: tempfile::TempDir,
    binary: PathBuf,
    env: Vec<(String, String)>,
    nodes: Vec<Option<Node>>,
}

impl TestCluster {
    pub fn builder(binary: impl Into<PathBuf>) -> TestClusterBuilder {
        TestClusterBuilder {
            binary: binary.into(),
            nodes: 2,
            env: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// 节点当前的监听地址；节点被 `kill` 后到 `restart` 之前没有地址。
    pub fn node(&self, index: usize) -> Option<&AddrFile> {
        self.nodes.get(index)?.as_ref().map(|node| &node.addrs)
    }

    /// 节点 stdout 与 stderr 合写的日志，重启后续写在同一个文件。
    pub fn log_path(&self, index: usize) -> PathBuf {
        self.node_directory(index).join("node.log")
    }

    pub fn kill(&mut self, index: usize) -> io::Result<()> {
        if let Some(mut node) = self.nodes.get_mut(index).and_then(Option::take) {
            node.child.kill()?;
            node.child.wait()?;
        }
        Ok(())
    }

    /// SIGSTOP：进程保留连接但不再响应，用来模拟卡死而不是崩溃。Task 存储是 SQLite 文件时避开节点持写锁的瞬间再冻结（Linux 读 `/proc/locks`，macOS 用 `F_GETLK`，边界见 `capabilities/task/STORAGE.md`），
    /// 测试进程自己不能持有这个库的连接：macOS 上探测关闭 fd 时会释放本进程在该文件上的 POSIX 锁。
    /// 每次冻结前最多放行 200 次（每次 20ms），始终持锁时返回 `TimedOut`；库文件不存在时返回 `NotFound`，两种情况节点都保持运行。
    pub fn stop(&self, index: usize) -> io::Result<()> {
        let database = freeze::sqlite_file(&self.tasks_url(), &self.node_directory(index));
        freeze::stop_outside_write_lock(self.pid(index)?, database.as_deref()).map(drop)
    }

    pub fn resume(&self, index: usize) -> io::Result<()> {
        freeze::send(self.pid(index)?, libc::SIGCONT)
    }

    /// 杀掉（若仍在运行）后重新启动，seeds 取其余在运行节点的 gossip 地址。
    pub async fn restart(&mut self, index: usize) -> io::Result<()> {
        self.kill(index)?;
        self.launch(index).await
    }

    /// 等到节点 `index` 的 `kxed_fabric_live_nodes` 等于 `expected`。
    pub async fn wait_live_nodes(
        &self,
        index: usize,
        expected: u64,
        timeout: Duration,
    ) -> io::Result<()> {
        let addrs = self.node(index).ok_or_else(|| not_running(index))?;
        let url = format!("http://{}/metrics", addrs.management.unwrap_or(addrs.http));
        let client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .map_err(io::Error::other)?;
        let deadline = Instant::now() + timeout;
        let mut observed = None;
        while Instant::now() < deadline {
            if let Ok(response) = client.get(&url).send().await {
                let text = response.text().await.unwrap_or_default();
                observed = live_nodes(&text);
                if observed == Some(expected) {
                    return Ok(());
                }
            }
            tokio::time::sleep(POLL).await;
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("node {index} reported {observed:?} live nodes, expected {expected}"),
        ))
    }

    fn pid(&self, index: usize) -> io::Result<libc::pid_t> {
        let node = self
            .nodes
            .get(index)
            .and_then(Option::as_ref)
            .ok_or_else(|| not_running(index))?;
        libc::pid_t::try_from(node.child.id()).map_err(io::Error::other)
    }

    fn tasks_url(&self) -> String {
        if let Some((_, url)) = self.env.iter().rev().find(|(key, _)| key == TASKS_URL) {
            return url.clone();
        }
        let database = self.directory.path().join("tasks.sqlite");
        format!("sqlite://{}?mode=rwc", database.display())
    }

    fn node_directory(&self, index: usize) -> PathBuf {
        self.directory.path().join(format!("node-{index}"))
    }

    async fn launch(&mut self, index: usize) -> io::Result<()> {
        let directory = self.node_directory(index);
        std::fs::create_dir_all(&directory)?;
        let addr_path = directory.join("addr.json");
        match std::fs::remove_file(&addr_path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.log_path(index))?;
        let seeds = self
            .nodes
            .iter()
            .flatten()
            .filter_map(|node| node.addrs.fabric_gossip)
            .map(|addr| addr.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let mut command = Command::new(&self.binary);
        command
            .current_dir(&directory)
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            .env("KXED__SERVER__ADDR_FILE", &addr_path);
        // 没有 seeds 的进程 quorum 只能是 1，声明规模会被判为少数派 quorum。
        if seeds.is_empty() {
            command.env_remove(EXPECTED_NODES);
        } else {
            command.env(EXPECTED_NODES, self.nodes.len().to_string());
        }
        command
            .envs(self.default_env(seeds))
            .envs(self.env.iter().map(|(key, value)| (key, value)));
        let mut child = command.spawn()?;
        match wait_for_addr_file(&mut child, &addr_path).await {
            Ok(addrs) => {
                self.nodes[index] = Some(Node { child, addrs });
                Ok(())
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                let log = self.log_path(index);
                Err(io::Error::new(
                    error.kind(),
                    format!("node {index}: {error}; see {}", log.display()),
                ))
            }
        }
    }

    fn default_env(&self, seeds: String) -> Vec<(&'static str, String)> {
        let any = "127.0.0.1:0".to_owned();
        vec![
            ("KXED__SERVER__HTTP__BIND", any.clone()),
            ("KXED__SERVER__TCP__BIND", any.clone()),
            ("KXED__SERVER__UDP__BIND", any.clone()),
            ("KXED__FABRIC__CLUSTER__BIND", any.clone()),
            ("KXED__FABRIC__GOSSIP__BIND", any),
            ("KXED__FABRIC__SEEDS", seeds),
            (TASKS_URL, self.tasks_url()),
        ]
    }
}

impl Drop for TestCluster {
    fn drop(&mut self) {
        for node in self.nodes.iter_mut().flatten() {
            let _ = node.child.kill();
            let _ = node.child.wait();
        }
    }
}

async fn wait_for_addr_file(child: &mut Child, path: &Path) -> io::Result<AddrFile> {
    let deadline = Instant::now() + READY_TIMEOUT;
    loop {
        if let Some(status) = child.try_wait()? {
            return Err(io::Error::other(format!(
                "exited with {status} before becoming ready"
            )));
        }
        match AddrFile::read(path) {
            Ok(addrs) => return Ok(addrs),
            Err(error) if Instant::now() >= deadline => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("did not become ready: {error}"),
                ));
            }
            Err(_) => tokio::time::sleep(POLL).await,
        }
    }
}

fn not_running(index: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("node {index} is not running"),
    )
}

fn live_nodes(metrics: &str) -> Option<u64> {
    metrics.lines().find_map(|line| {
        line.strip_prefix("kxed_fabric_live_nodes ")?
            .trim()
            .parse()
            .ok()
    })
}
