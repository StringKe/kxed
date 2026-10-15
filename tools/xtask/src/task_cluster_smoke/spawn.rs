use crate::support::{
    self,
    config_layer::{FULL_BACKEND_PROCESS_LOCAL, PROCESS_LOCAL_KEY},
    jwt::Signer,
    process::{self, ChildGuard},
    smoke_ports::SmokePorts,
};
use anyhow::{ensure, Context, Result};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

const DEFAULT_A: SmokePorts = SmokePorts {
    http: 18281,
    tcp: 18285,
    udp: 18287,
    cluster: 18291,
    gossip: 18293,
};
const DEFAULT_B: SmokePorts = SmokePorts {
    http: 18282,
    tcp: 18286,
    udp: 18288,
    cluster: 18292,
    gossip: 18294,
};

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
        "kxed-example-full-backend",
    ]))?;
    Ok(support::target_directory(&root)?
        .join("debug")
        .join("kxed-example-full-backend"))
}

/// 两个节点在 `KXED_SMOKE_PORT_BASE` 下占第 3、4 个槽位。
pub fn ports() -> Result<[SmokePorts; 2]> {
    if let Some(ports) = PORTS.get() {
        return Ok(*ports);
    }
    let ports = [
        SmokePorts::resolve(3, DEFAULT_A)?,
        SmokePorts::resolve(4, DEFAULT_B)?,
    ];
    Ok(*PORTS.get_or_init(|| ports))
}

pub fn http_a() -> u16 {
    PORTS.get().expect("task-cluster ports resolved before use")[0].http
}

pub fn http_b() -> u16 {
    PORTS.get().expect("task-cluster ports resolved before use")[1].http
}

pub fn require_ports_available() -> Result<()> {
    ports()?.iter().try_for_each(SmokePorts::require_available)
}

pub static OPERATOR_TOKEN: OnceLock<String> = OnceLock::new();

// 共享临时库让 Task 恢复证据独立于 Fabric 的 quorum 与进程工作目录。
pub fn spawn_nodes(binary: &Path, log_dir: &Path) -> Result<ClusterNodes> {
    let log_a = log_dir.join("node_a.log");
    let log_b = log_dir.join("node_b.log");
    let (signer, key) = Signer::random()?;
    let session_key = random_session_key()?;
    let _ = OPERATOR_TOKEN.set(signer.operator()?);
    let [a, b] = ports()?;
    let shared = [
        ("KXED__AUTH__JWT__SECRET", key),
        ("KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64", session_key),
        ("KXED__FABRIC__PLACEMENT__QUORUM", "2".to_owned()),
    ];
    let node = |own: &SmokePorts, peer: &SmokePorts| {
        let mut env = own.bind_env(true);
        env.push(("KXED__FABRIC__SEEDS", format!("127.0.0.1:{}", peer.gossip)));
        env.extend(shared.iter().cloned());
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

/// full-backend 只在 local overlay 带演示 cookie 密钥，testing 环境必须像部署一样注入。
pub(crate) fn random_session_key() -> Result<String> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let mut key = vec![0; 64];
    getrandom::fill(&mut key).map_err(|_| anyhow::anyhow!("system randomness unavailable"))?;
    Ok(STANDARD.encode(key))
}

fn launch_node(binary: &Path, log_path: &Path, envs: &[(&str, String)]) -> Result<ChildGuard> {
    ensure!(
        binary.is_file(),
        "missing full-backend binary: {}",
        binary.display()
    );
    let stdout = File::create(log_path)?;
    let stderr = stdout.try_clone()?;
    let directory = log_path.parent().context("process log has no directory")?;
    let storage_url = format!(
        "sqlite://{}?mode=rwc",
        directory.join("tasks.sqlite").display()
    );
    let mut command = Command::new(binary);
    command
        .current_dir(directory)
        .env_clear()
        .env("KXED__TASKS__STORAGE__URL", storage_url)
        .env("KXED__TASKS__STORAGE__LEASE_DURATION", "3s")
        .env("KXED__TASKS__STORAGE__POLL_INTERVAL", "50ms")
        .env(PROCESS_LOCAL_KEY, FULL_BACKEND_PROCESS_LOCAL)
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
