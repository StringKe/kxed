//! 被测进程的启动与信号：每个进程是一个真实的 `kxed-resident-node`，端口由
//! orchestrator 预留后以 `KXED__*` 环境变量传入，seeds 互指，quorum 取多数派。

use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::process::{Child, Command};

pub(super) struct Ports {
    pub http: SocketAddr,
    pub tcp: SocketAddr,
    pub udp: SocketAddr,
    pub cluster: SocketAddr,
    pub gossip: SocketAddr,
}

impl Ports {
    pub fn reserve() -> Result<Self, String> {
        Ok(Self {
            http: reserve_tcp()?,
            tcp: reserve_tcp()?,
            udp: reserve_udp()?,
            cluster: reserve_tcp()?,
            gossip: reserve_udp()?,
        })
    }
}

fn reserve_tcp() -> Result<SocketAddr, String> {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .map_err(|error| error.to_string())
}

fn reserve_udp() -> Result<SocketAddr, String> {
    UdpSocket::bind("127.0.0.1:0")
        .and_then(|socket| socket.local_addr())
        .map_err(|error| error.to_string())
}

pub(super) struct Node {
    pub index: usize,
    pub http: SocketAddr,
    child: Option<Child>,
}

impl Node {
    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().and_then(Child::id)
    }

    pub fn forget(&mut self) {
        self.child = None;
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.start_kill();
        }
    }
}

pub(super) struct Settings<'a> {
    pub bin: &'a Path,
    pub store: &'a Path,
    pub cluster_id: &'a str,
    pub quorum: usize,
}

/// 全部多进程门禁里唯一一组开着 `fabric.psk` 的进程：PSK 改变握手 transcript 与
/// gossip kv 取值格式，只有真实跑一遍才能证明 mesh 形成、冻结重连与 crash 接管
/// 在认证通道上同样成立。取值只需满足最小长度，harness 之外不复用。
const PSK: &str = "kxed-resident-harness-psk";

/// `lease_ttl + claim_grace` 是接管窗口，框架另有 1s 下限（新 owner 的 fence 秒
/// 基数必须严格大于前任），所以这里配的 700ms 实际按 1s 生效；配置本身仍要满足
/// `lease_ttl >= 4 * lease_tick` 与 `release_timeout < call_timeout`。
const RESIDENT_ENV: &[(&str, &str)] = &[
    ("KXED__RESIDENTS__PLACEMENT__LEASE_TICK", "100ms"),
    ("KXED__RESIDENTS__PLACEMENT__LEASE_TTL", "500ms"),
    ("KXED__RESIDENTS__PLACEMENT__CLAIM_GRACE", "200ms"),
    ("KXED__RESIDENTS__PLACEMENT__RELEASE_TIMEOUT", "300ms"),
    ("KXED__RESIDENTS__CALL_TIMEOUT", "2s"),
    ("KXED__RESIDENTS__DEACTIVATE_TIMEOUT", "1s"),
];

pub(super) fn takeover_window() -> Duration {
    Duration::from_secs(1)
}

pub(super) fn spawn(
    settings: &Settings<'_>,
    index: usize,
    ports: &Ports,
    seeds: &str,
) -> Result<Node, String> {
    let mut command = Command::new(settings.bin);
    command
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .current_dir(settings.store)
        .env("KXED_RESIDENT_STORE", settings.store.join("store"))
        .env("KXED__SERVER__HTTP__BIND", ports.http.to_string())
        .env("KXED__SERVER__TCP__BIND", ports.tcp.to_string())
        .env("KXED__SERVER__UDP__BIND", ports.udp.to_string())
        .env("KXED__FABRIC__CLUSTER__BIND", ports.cluster.to_string())
        .env("KXED__FABRIC__GOSSIP__BIND", ports.gossip.to_string())
        .env(
            "KXED__FABRIC__CLUSTER__ADVERTISE",
            ports.cluster.to_string(),
        )
        .env("KXED__FABRIC__GOSSIP__ADVERTISE", ports.gossip.to_string())
        .env("KXED__FABRIC__SEEDS", seeds)
        .env(
            "KXED__FABRIC__PLACEMENT__QUORUM",
            settings.quorum.to_string(),
        )
        .env("KXED__FABRIC__CLUSTER_ID", settings.cluster_id)
        .env("KXED__FABRIC__PSK", PSK)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log_file(settings.store, index)?));
    for (key, value) in RESIDENT_ENV {
        command.env(key, value);
    }
    let child = command.spawn().map_err(|error| error.to_string())?;
    Ok(Node {
        index,
        http: ports.http,
        child: Some(child),
    })
}

fn log_file(store: &Path, index: usize) -> Result<std::fs::File, String> {
    std::fs::File::create(store.join(format!("node-{index}.log")))
        .map_err(|error| error.to_string())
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

pub(super) struct TempWorkspace {
    path: PathBuf,
}

impl TempWorkspace {
    pub fn new() -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!(
            "kxed-resident-harness-{}-{}",
            std::process::id(),
            kxed_bench::epoch_ms()
        ));
        std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

pub(super) fn node_bin() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("KXED_RESIDENT_NODE_BIN") {
        return Ok(PathBuf::from(path));
    }
    let current = std::env::current_exe().map_err(|error| error.to_string())?;
    let sibling = current.with_file_name("kxed-resident-node");
    if sibling.is_file() {
        Ok(sibling)
    } else {
        Err(format!(
            "kxed-resident-node not found next to {}",
            current.display()
        ))
    }
}
