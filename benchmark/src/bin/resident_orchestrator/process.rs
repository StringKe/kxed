//! 被测进程的启动与信号：每个进程是一个真实的 `kxed-resident-node`，端口由
//! launcher 分配（local 预留临时端口，docker 用实例 IP 上的固定端口）后以
//! `KXED__*` 环境变量传入，seeds 互指，quorum 取多数派。

use kxed_bench::launch::{ports, Instance, Launcher, Reservation};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

/// docker 放置下 HTTP 绑定实例 IP，非回环绑定必须带 management 端口，`/readyz` 与 `/metrics` 只在这里应答。
const MANAGEMENT_PORT: u16 = 9090;

pub(super) struct Ports {
    pub http: SocketAddr,
    pub management: SocketAddr,
    pub tcp: SocketAddr,
    pub udp: SocketAddr,
    pub cluster: SocketAddr,
    pub gossip: SocketAddr,
    held: Vec<Reservation>,
}

impl Ports {
    /// 全部预留一直占位到 `start` 拉起进程前，否则 local 模式的内核会把刚释放的端口再分给下一次 bind(0)。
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
            http: held[0].address,
            management: held[1].address,
            tcp: held[2].address,
            udp: held[3].address,
            cluster: held[4].address,
            gossip: held[5].address,
            held,
        })
    }
}

pub(super) struct Node {
    pub index: usize,
    pub http: SocketAddr,
    /// `/readyz` 与 `/metrics` 的地址；业务路由仍走 `http`。
    pub ops: SocketAddr,
    /// `None` 时不设 `fabric.node_id`，每次拉起都由框架生成新身份。
    node_id: Option<String>,
    generation: u64,
    ports: Ports,
    seeds: String,
    child: Option<Instance>,
}

impl Node {
    /// 发信号与判定执行者用的 PID；docker 模式在 `identify` 之前为空。
    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().and_then(Instance::worker_pid)
    }

    pub fn identify(&mut self, pid: u32) -> Result<(), String> {
        let child = self.child.as_mut().ok_or("node is not running")?;
        child
            .identify(pid)
            .map(|_| ())
            .map_err(|error| format!("node {}: {error}", self.index))
    }

    pub fn node_id(&self) -> Option<&str> {
        self.node_id.as_deref()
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
    pub launcher: &'a Launcher,
    pub bin: &'a Path,
    pub store: &'a Path,
    pub cluster_id: &'a str,
    pub quorum: usize,
    /// C1 假账号服务的地址；只有 account 场景设置，写进 `KXED_BENCH_RESIDENT_ACCOUNT_UPSTREAM`。
    pub upstream: Option<String>,
    /// false 时进程不带 `fabric.node_id`，R12 用它模拟每个 Pod 都是新身份的滚动发布。
    pub explicit_identity: bool,
}

/// `lease_duration + claim_grace` 是接管窗口，框架另有 1s 下限（新 owner 的 fence 秒
/// 基数必须严格大于前任），所以这里配的 700ms 实际按 1s 生效；配置本身仍要满足
/// `lease_duration >= 4 * lease_renew_interval` 与 `release_timeout < call_timeout`。
const RESIDENT_ENV: &[(&str, &str)] = &[
    ("KXED__RESIDENTS__PLACEMENT__LEASE_RENEW_INTERVAL", "100ms"),
    ("KXED__RESIDENTS__PLACEMENT__LEASE_DURATION", "500ms"),
    ("KXED__RESIDENTS__PLACEMENT__CLAIM_GRACE", "200ms"),
    ("KXED__RESIDENTS__PLACEMENT__RELEASE_TIMEOUT", "300ms"),
    ("KXED__RESIDENTS__CALL_TIMEOUT", "2s"),
    ("KXED__RESIDENTS__DEACTIVATE_TIMEOUT", "1s"),
    // 工作目录是跨机器的共享目录，默认的 SQLite Task 文件落在其上会被多台机器共用 WAL。
    ("KXED__TASKS__STORAGE__URL", "sqlite::memory:"),
];

pub(super) fn takeover_window() -> Duration {
    Duration::from_secs(1)
}

pub(super) fn lease_duration() -> Duration {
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
        ops: ports.management,
        node_id: settings.explicit_identity.then(|| node_id_of(index)),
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
    let ports = Ports::reserve(settings.launcher, index)?;
    let node = &mut nodes[index];
    node.http = ports.http;
    node.ops = ports.management;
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
    node.ports.held.clear();
    let ports = &node.ports;
    let log = log_file(settings.store, node.index, node.generation)?;
    let mut launch = settings
        .launcher
        .launch(node.index, settings.bin)
        .workdir(settings.store)
        .env("KXED_BENCH_RESIDENT_STORE", settings.store.join("store"))
        .env("KXED__SERVER__HTTP__BIND", ports.http.to_string())
        .env(
            "KXED__SERVER__MANAGEMENT__BIND",
            ports.management.to_string(),
        )
        .env("KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY", "true")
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
        .env("KXED__FABRIC__CLUSTER__ID", settings.cluster_id)
        .stdio(Stdio::null(), Stdio::null(), Stdio::from(log));
    if let Some(node_id) = &node.node_id {
        launch = launch
            .env("KXED__FABRIC__NODE_ID", node_id)
            .env("KXED__FABRIC__GENERATION", node.generation.to_string());
    }
    if !settings.launcher.isolated() {
        launch = launch.env("PATH", std::env::var_os("PATH").unwrap_or_default());
    }
    for (key, value) in RESIDENT_ENV {
        launch = launch.env(key, *value);
    }
    if let Some(upstream) = &settings.upstream {
        launch = launch.env("KXED_BENCH_RESIDENT_ACCOUNT_UPSTREAM", upstream);
    }
    node.child = Some(launch.spawn()?);
    Ok(())
}

fn log_file(store: &Path, index: usize, generation: u64) -> Result<std::fs::File, String> {
    std::fs::File::create(store.join(format!("node-{index}-{generation}.log")))
        .map_err(|error| error.to_string())
}

pub(super) async fn signal(pid: u32, signal: &str) -> Result<(), String> {
    kxed_bench::launch::signal(pid, signal)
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
    pub fn new(root: &Path) -> Result<Self, String> {
        let path = root.join(format!(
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
    if let Some(path) = std::env::var_os("KXED_BENCH_RESIDENT_NODE_BIN") {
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
