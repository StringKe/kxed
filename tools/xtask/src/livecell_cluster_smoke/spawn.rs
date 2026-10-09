use crate::support::{
    self,
    process::{self, ChildGuard},
    smoke_ports::SmokePorts,
};
use anyhow::{ensure, Context, Result};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

const DEFAULT_A: SmokePorts = SmokePorts {
    http: 18181,
    tcp: 18185,
    udp: 18187,
    cluster: 18191,
    gossip: 18193,
};
const DEFAULT_B: SmokePorts = SmokePorts {
    http: 18182,
    tcp: 18186,
    udp: 18188,
    cluster: 18192,
    gossip: 18194,
};
pub const BROADCAST_TOKEN: &str = "cluster-smoke-broadcast-token";
const UPLOAD_TOKEN_SECRET: &str = "livecell-cluster-smoke-upload-token-secret";

static PORTS: OnceLock<[SmokePorts; 2]> = OnceLock::new();

pub struct ClusterNodes {
    pub process_a: ChildGuard,
    pub process_b: ChildGuard,
    pub log_a: PathBuf,
    pub log_b: PathBuf,
}

pub fn build_example() -> Result<PathBuf> {
    let root = support::workspace_root();
    support::run(Command::new("cargo").current_dir(&root).args([
        "build",
        "--locked",
        "-p",
        "kxed-example-livecell-cluster",
    ]))?;
    Ok(support::target_directory(&root)?
        .join("debug")
        .join("kxed-example-livecell-cluster"))
}

/// 两个节点在 `KXED_SMOKE_PORT_BASE` 下占第 1、2 个槽位。
pub fn ports() -> Result<[SmokePorts; 2]> {
    if let Some(ports) = PORTS.get() {
        return Ok(*ports);
    }
    let ports = [
        SmokePorts::resolve(1, DEFAULT_A)?,
        SmokePorts::resolve(2, DEFAULT_B)?,
    ];
    Ok(*PORTS.get_or_init(|| ports))
}

pub fn http_a() -> u16 {
    PORTS
        .get()
        .expect("livecell-cluster ports resolved before use")[0]
        .http
}

pub fn http_b() -> u16 {
    PORTS
        .get()
        .expect("livecell-cluster ports resolved before use")[1]
        .http
}

pub fn require_ports_available() -> Result<()> {
    ports()?.iter().try_for_each(SmokePorts::require_available)
}

pub fn spawn_nodes(binary: &Path, shared_dir: &Path, log_dir: &Path) -> Result<ClusterNodes> {
    let log_a = log_dir.join("node_a.log");
    let log_b = log_dir.join("node_b.log");
    let shared_str = shared_dir.to_str().context("invalid shared dir path")?;
    let [a, b] = ports()?;
    let node = |own: &SmokePorts, peer: &SmokePorts| {
        let mut env = own.bind_env(false);
        env.extend([
            ("KXED_ENV", "testing".to_owned()),
            ("KXED__FABRIC__SEEDS", format!("127.0.0.1:{}", peer.gossip)),
            ("KXED__FABRIC__PLACEMENT__QUORUM", "2".to_owned()),
            ("KXED__LIVECELL__FORWARD__GONE_GRACE", "500ms".to_owned()),
            ("KXED__LIVECELL_CLUSTER__SHARED_DIR", shared_str.to_owned()),
        ]);
        env
    };
    let process_a = launch_node(binary, &log_a, &node(&a, &b))?;
    let process_b = launch_node(binary, &log_b, &node(&b, &a))?;
    Ok(ClusterNodes {
        process_a,
        process_b,
        log_a,
        log_b,
    })
}

fn launch_node(binary: &Path, log_path: &Path, envs: &[(&str, String)]) -> Result<ChildGuard> {
    ensure!(
        binary.is_file(),
        "missing cluster example binary: {}",
        binary.display()
    );
    let stdout = File::create(log_path)?;
    let stderr = stdout.try_clone()?;
    let mut command = Command::new(binary);
    command
        .current_dir(log_path.parent().context("process log has no directory")?)
        .env_clear()
        .env("KXED__TASKS__STORAGE__URL", "sqlite::memory:")
        .env("KXED__LIVECELL_CLUSTER__BROADCAST_TOKEN", BROADCAST_TOKEN)
        .env(
            "KXED__LIVECELL_CLUSTER__UPLOAD_TOKEN_SECRET",
            UPLOAD_TOKEN_SECRET,
        )
        .envs(envs.iter().map(|(key, value)| (*key, value)))
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr));
    command
        .spawn()
        .map(ChildGuard::new)
        .with_context(|| format!("could not launch cluster node {}", binary.display()))
}

pub fn force_cleanup(nodes: &mut ClusterNodes) {
    process::force_cleanup(&mut nodes.process_a);
    process::force_cleanup(&mut nodes.process_b);
}
