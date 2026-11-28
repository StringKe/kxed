//! 被测进程是完整的 `kxed-resident-node`：它同时有 HTTP、Resident 与 management 端点，33 个进程在同一台 Linux 主机的回环上互联，端口由 launcher 预留后以 `KXED__*` 传入。

use kxed_bench::launch::{ports, Instance, Launcher, Reservation};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

const MANAGEMENT_PORT: u16 = 9090;

/// 缩短租约让接管与放置恢复在秒级完成；`tasks.storage.url` 用内存库，避免 33 个进程共用工作目录里的 SQLite 文件。
const NODE_ENV: &[(&str, &str)] = &[
    ("KXED__RESIDENTS__PLACEMENT__LEASE_RENEW_INTERVAL", "100ms"),
    ("KXED__RESIDENTS__PLACEMENT__LEASE_DURATION", "500ms"),
    ("KXED__RESIDENTS__PLACEMENT__CLAIM_GRACE", "200ms"),
    ("KXED__RESIDENTS__PLACEMENT__RELEASE_TIMEOUT", "300ms"),
    ("KXED__RESIDENTS__CALL_TIMEOUT", "2s"),
    ("KXED__RESIDENTS__DEACTIVATE_TIMEOUT", "1s"),
    ("KXED__TASKS__STORAGE__URL", "sqlite::memory:"),
];

pub(super) struct Node {
    pub index: usize,
    pub http: SocketAddr,
    /// `/readyz` 与 `/metrics` 的地址。
    pub ops: SocketAddr,
    gossip: SocketAddr,
    cluster: SocketAddr,
    tcp: SocketAddr,
    udp: SocketAddr,
    held: Vec<Reservation>,
    child: Option<Instance>,
}

impl Node {
    /// 一次预留全部端口并一直占位到 [`Node::start`]，否则内核会把刚释放的端口再分给下一次 `bind(0)`。
    pub fn reserve(launcher: &Launcher, index: usize) -> Result<Self, String> {
        let held = vec![
            launcher.reserve_tcp(index, ports::HTTP)?,
            launcher.reserve_tcp(index, MANAGEMENT_PORT)?,
            launcher.reserve_tcp(index, ports::TCP)?,
            launcher.reserve_udp(index, ports::UDP)?,
            launcher.reserve_tcp(index, ports::CLUSTER)?,
            launcher.reserve_udp(index, ports::GOSSIP)?,
        ];
        Ok(Self {
            index,
            http: held[0].address,
            ops: held[1].address,
            tcp: held[2].address,
            udp: held[3].address,
            cluster: held[4].address,
            gossip: held[5].address,
            held,
            child: None,
        })
    }

    pub fn gossip(&self) -> SocketAddr {
        self.gossip
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().and_then(Instance::worker_pid)
    }

    pub fn is_running(&self) -> bool {
        self.child.is_some()
    }

    /// 进程已退出时返回错误，附带 stderr 末尾几行，临时目录随后会被删除。
    pub fn ensure_running(&mut self, log: &Path) -> Result<(), String> {
        let Some(child) = self.child.as_mut() else {
            return Err(format!("node {} is not running", self.index));
        };
        match child.try_wait().map_err(|error| error.to_string())? {
            None => Ok(()),
            Some(status) => {
                self.child = None;
                Err(format!(
                    "node {} exited early with {status}; stderr: {}",
                    self.index,
                    stderr_tail(log)
                ))
            }
        }
    }

    pub async fn kill(&mut self) -> Result<(), String> {
        let mut child = self
            .child
            .take()
            .ok_or_else(|| format!("node {} already stopped", self.index))?;
        child.start_kill()?;
        child
            .wait()
            .await
            .map(drop)
            .map_err(|error| error.to_string())
    }

    pub fn start(&mut self, spec: &Spec<'_>, seeds: &str) -> Result<(), String> {
        self.held.clear();
        let log = std::fs::File::create(spec.log(self.index)).map_err(|error| error.to_string())?;
        let mut launch = spec
            .launcher
            .launch(self.index, spec.bin)
            .workdir(spec.dir)
            .env("KXED_BENCH_RESIDENT_STORE", spec.dir.join("store"))
            .env("KXED__SERVER__HTTP__BIND", self.http.to_string())
            .env("KXED__SERVER__MANAGEMENT__BIND", self.ops.to_string())
            .env("KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY", "true")
            .env("KXED__SERVER__TCP__BIND", self.tcp.to_string())
            .env("KXED__SERVER__UDP__BIND", self.udp.to_string())
            .env("KXED__FABRIC__CLUSTER__BIND", self.cluster.to_string())
            .env("KXED__FABRIC__GOSSIP__BIND", self.gossip.to_string())
            .env("KXED__FABRIC__CLUSTER__ADVERTISE", self.cluster.to_string())
            .env("KXED__FABRIC__GOSSIP__ADVERTISE", self.gossip.to_string())
            .env("KXED__FABRIC__SEEDS", seeds)
            .env("KXED__FABRIC__PLACEMENT__QUORUM", spec.quorum.to_string())
            .env("KXED__FABRIC__CLUSTER__ID", spec.cluster_id)
            .env("KXED__FABRIC__NODE_ID", node_id_of(self.index))
            .env("KXED__FABRIC__GENERATION", spec.generation.to_string())
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .stdio(Stdio::null(), Stdio::null(), Stdio::from(log));
        for (key, value) in NODE_ENV {
            launch = launch.env(key, *value);
        }
        self.child = Some(launch.spawn()?);
        Ok(())
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.start_kill();
        }
    }
}

pub(super) struct Spec<'a> {
    pub launcher: &'a Launcher,
    pub bin: &'a Path,
    pub dir: &'a Path,
    pub cluster_id: &'a str,
    pub quorum: usize,
    pub generation: u64,
}

impl Spec<'_> {
    pub fn log(&self, index: usize) -> PathBuf {
        self.dir.join(format!("node-{index}.log"))
    }
}

/// NodeId 按下标单调递增：下标最大的进程在「最小 32 个 NodeId」的 projection 之外，哪些进程被挡在外面因此是确定的，而不是随机身份决定的。
fn node_id_of(index: usize) -> String {
    format!(
        "{:032x}",
        0x0f0f_0000_0000_0000_0000_0000_0000_0001u128 + index as u128
    )
}

fn stderr_tail(log: &Path) -> String {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    lines[lines.len().saturating_sub(6)..].join(" | ")
}

pub(super) async fn wait_clean_exit(nodes: &mut [Node], timeout: Duration) -> Result<(), String> {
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
                Some(status) => return Err(format!("node {} exited {status}", node.index)),
            }
        }
        if running == 0 {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Err("nodes did not exit cleanly before the deadline".into())
}
