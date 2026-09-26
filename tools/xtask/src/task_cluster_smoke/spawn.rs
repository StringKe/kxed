use crate::support::{self, jwt::Signer, process};
use anyhow::{ensure, Context, Result};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;

pub const PORT_HTTP_A: u16 = 18281;
pub const PORT_HTTP_B: u16 = 18282;
const PORT_TCP_A: u16 = 18285;
const PORT_TCP_B: u16 = 18286;
const PORT_UDP_A: u16 = 18287;
const PORT_UDP_B: u16 = 18288;
const PORT_CLUSTER_A: u16 = 18291;
const PORT_CLUSTER_B: u16 = 18292;
const PORT_GOSSIP_A: u16 = 18293;
const PORT_GOSSIP_B: u16 = 18294;

pub struct ClusterNodes {
    pub process_a: Child,
    pub process_b: Child,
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
        .join("kxed-full-backend"))
}

pub fn require_ports_available() -> Result<()> {
    process::require_ports_available(
        &[
            PORT_HTTP_A,
            PORT_HTTP_B,
            PORT_TCP_A,
            PORT_TCP_B,
            PORT_CLUSTER_A,
            PORT_CLUSTER_B,
        ],
        &[PORT_UDP_A, PORT_UDP_B, PORT_GOSSIP_A, PORT_GOSSIP_B],
    )
}

pub static OPERATOR_TOKEN: OnceLock<String> = OnceLock::new();

// 共享临时库让 Task 恢复证据独立于 Fabric 的 quorum 与进程工作目录。
pub fn spawn_nodes(binary: &Path, log_dir: &Path) -> Result<ClusterNodes> {
    let log_a = log_dir.join("node_a.log");
    let log_b = log_dir.join("node_b.log");
    let (signer, key) = Signer::random()?;
    let _ = OPERATOR_TOKEN.set(signer.operator()?);

    let mut process_a = launch_node(
        binary,
        &log_a,
        &[
            ("KXED_ENV", "testing"),
            ("KXED__ACCESS__JWT_KEY_BASE64", &key),
            (
                "KXED__SERVER__HTTP__BIND",
                &format!("127.0.0.1:{PORT_HTTP_A}"),
            ),
            (
                "KXED__SERVER__TCP__BIND",
                &format!("127.0.0.1:{PORT_TCP_A}"),
            ),
            (
                "KXED__SERVER__UDP__BIND",
                &format!("127.0.0.1:{PORT_UDP_A}"),
            ),
            (
                "KXED__FABRIC__CLUSTER__BIND",
                &format!("127.0.0.1:{PORT_CLUSTER_A}"),
            ),
            (
                "KXED__FABRIC__GOSSIP__BIND",
                &format!("127.0.0.1:{PORT_GOSSIP_A}"),
            ),
            ("KXED__FABRIC__SEEDS", &format!("127.0.0.1:{PORT_GOSSIP_B}")),
            ("KXED__FABRIC__PLACEMENT__QUORUM", "2"),
        ],
    )?;

    let process_b = launch_node(
        binary,
        &log_b,
        &[
            ("KXED_ENV", "testing"),
            ("KXED__ACCESS__JWT_KEY_BASE64", &key),
            (
                "KXED__SERVER__HTTP__BIND",
                &format!("127.0.0.1:{PORT_HTTP_B}"),
            ),
            (
                "KXED__SERVER__TCP__BIND",
                &format!("127.0.0.1:{PORT_TCP_B}"),
            ),
            (
                "KXED__SERVER__UDP__BIND",
                &format!("127.0.0.1:{PORT_UDP_B}"),
            ),
            (
                "KXED__FABRIC__CLUSTER__BIND",
                &format!("127.0.0.1:{PORT_CLUSTER_B}"),
            ),
            (
                "KXED__FABRIC__GOSSIP__BIND",
                &format!("127.0.0.1:{PORT_GOSSIP_B}"),
            ),
            ("KXED__FABRIC__SEEDS", &format!("127.0.0.1:{PORT_GOSSIP_A}")),
            ("KXED__FABRIC__PLACEMENT__QUORUM", "2"),
        ],
    );
    let process_b = match process_b {
        Ok(process) => process,
        Err(error) => {
            // 第二个进程没起来时第一个已经在跑，不收掉它就是孤儿进程占着固定端口。
            let _ = process_a.kill();
            let _ = process_a.wait();
            return Err(error);
        }
    };

    Ok(ClusterNodes {
        process_a,
        process_b,
        log_a,
        log_b,
    })
}

fn launch_node(binary: &Path, log_path: &Path, envs: &[(&str, &str)]) -> Result<Child> {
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
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr));
    for (key, val) in envs {
        command.env(key, val);
    }
    command
        .spawn()
        .with_context(|| format!("could not launch cluster node {}", binary.display()))
}

pub fn force_cleanup(nodes: &mut ClusterNodes) {
    process::force_cleanup(&mut nodes.process_a);
    process::force_cleanup(&mut nodes.process_b);
}
