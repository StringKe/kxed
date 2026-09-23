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
    node_id: String,
    generation: u64,
    ports: Ports,
    seeds: String,
    child: Option<Child>,
}

impl Node {
    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().and_then(Child::id)
    }

    pub fn node_id(&self) -> &str {
        &self.node_id
    }

    pub fn forget(&mut self) {
        self.child = None;
    }

    pub fn is_running(&self) -> bool {
        self.child.is_some()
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

pub(super) fn lease_ttl() -> Duration {
    Duration::from_millis(500)
}

/// `fabric.node_id` 与 `fabric.generation` 必须成对给出（`crates/fabric/src/config/mod.rs`
/// 的 `identity`），否则启动就被拒绝。显式身份让 HRW 排名跨重启稳定，R8 的
/// 「同 NodeId 重启后重新赢回同一个 key」才有确定的期望。
fn node_id_of(index: usize) -> String {
    format!(
        "{:032x}",
        0xbe0c_0000_0000_0000_0000_0000_0000_0001u128 + index as u128
    )
}

pub(super) fn spawn(
    settings: &Settings<'_>,
    index: usize,
    ports: Ports,
    seeds: &str,
) -> Result<Node, String> {
    let mut node = Node {
        index,
        http: ports.http,
        node_id: node_id_of(index),
        generation: kxed_bench::epoch_ms(),
        ports,
        seeds: seeds.to_string(),
        child: None,
    };
    start(settings, &mut node)?;
    Ok(node)
}

/// 同一个 NodeId、递增一代重新拉起，端口全部重新预留。被 SIGKILL 的进程留下的
/// TIME_WAIT 连接会让复用同一组端口的监听间歇 `AddrInUse`；HRW 身份只由 NodeId
/// 决定，换端口不改变归属判定，generation 递增才是「新一轮进程」的信号。
pub(super) fn respawn(
    settings: &Settings<'_>,
    nodes: &mut [Node],
    index: usize,
) -> Result<(), String> {
    let ports = Ports::reserve()?;
    let node = &mut nodes[index];
    node.http = ports.http;
    node.ports = ports;
    node.generation += 1;
    reseed(nodes);
    start(settings, &mut nodes[index])
}

/// gossip 端口变了就把全部进程的 seeds 重算一遍。seeds 只在各自启动时读一次，
/// 保持它与当前地址一致，后续任何一次重启才不会拿着已经消失的地址去 bootstrap。
fn reseed(nodes: &mut [Node]) {
    let gossip: Vec<String> = nodes.iter().map(|n| n.ports.gossip.to_string()).collect();
    for (index, node) in nodes.iter_mut().enumerate() {
        node.seeds = gossip
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .map(|(_, seed)| seed.as_str())
            .collect::<Vec<_>>()
            .join(",");
    }
}

fn start(settings: &Settings<'_>, node: &mut Node) -> Result<(), String> {
    let ports = &node.ports;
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
        .env("KXED__FABRIC__SEEDS", &node.seeds)
        .env(
            "KXED__FABRIC__PLACEMENT__QUORUM",
            settings.quorum.to_string(),
        )
        .env("KXED__FABRIC__CLUSTER_ID", settings.cluster_id)
        .env("KXED__FABRIC__PSK", PSK)
        .env("KXED__FABRIC__NODE_ID", &node.node_id)
        .env("KXED__FABRIC__GENERATION", node.generation.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log_file(
            settings.store,
            node.index,
            node.generation,
        )?));
    for (key, value) in RESIDENT_ENV {
        command.env(key, value);
    }
    node.child = Some(command.spawn().map_err(|error| error.to_string())?);
    Ok(())
}

fn log_file(store: &Path, index: usize, generation: u64) -> Result<std::fs::File, String> {
    std::fs::File::create(store.join(format!("node-{index}-{generation}.log")))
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

/// 单个进程的退出码断言；`Ok(())` 表示已经回收且退出码为 0。
pub(super) async fn wait_exit(node: &mut Node, timeout: Duration) -> Result<(), String> {
    let started = Instant::now();
    while started.elapsed() <= timeout {
        let Some(child) = node.child.as_mut() else {
            return Ok(());
        };
        match child.try_wait().map_err(|error| error.to_string())? {
            None => {}
            Some(status) if status.success() => {
                node.child = None;
                return Ok(());
            }
            Some(status) => return Err(format!("node {} exited {status}", node.index)),
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Err(format!(
        "node {} did not exit before the deadline",
        node.index
    ))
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
