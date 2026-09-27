use crate::support::{
    self,
    process::{self, ChildGuard},
};
use anyhow::{ensure, Context, Result};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const PORT_HTTP_A: u16 = 18181;
pub const PORT_HTTP_B: u16 = 18182;
pub const PORT_CLUSTER_A: u16 = 18191;
pub const PORT_CLUSTER_B: u16 = 18192;
pub const PORT_GOSSIP_A: u16 = 18193;
pub const PORT_GOSSIP_B: u16 = 18194;
pub const PORT_TCP_A: u16 = 18185;
pub const PORT_TCP_B: u16 = 18186;
pub const PORT_UDP_A: u16 = 18187;
pub const PORT_UDP_B: u16 = 18188;
pub const BROADCAST_TOKEN: &str = "cluster-smoke-broadcast-token";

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

pub fn require_ports_available() -> Result<()> {
    process::require_ports_available(
        &[
            PORT_HTTP_A,
            PORT_HTTP_B,
            PORT_CLUSTER_A,
            PORT_CLUSTER_B,
            PORT_TCP_A,
            PORT_TCP_B,
        ],
        &[PORT_GOSSIP_A, PORT_GOSSIP_B, PORT_UDP_A, PORT_UDP_B],
    )
}

pub fn spawn_nodes(binary: &Path, shared_dir: &Path, log_dir: &Path) -> Result<ClusterNodes> {
    let log_a = log_dir.join("node_a.log");
    let log_b = log_dir.join("node_b.log");
    let shared_str = shared_dir.to_str().context("invalid shared dir path")?;

    let process_a = launch_node(
        binary,
        &log_a,
        &[
            ("KXED_ENV", "testing"),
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
            ("KXED__LIVECELL__FORWARD__GONE_GRACE", "500ms"),
            ("KXED_EXAMPLE_SHARED_DIR", shared_str),
        ],
    )?;

    let process_b = launch_node(
        binary,
        &log_b,
        &[
            ("KXED_ENV", "testing"),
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
            ("KXED__LIVECELL__FORWARD__GONE_GRACE", "500ms"),
            ("KXED_EXAMPLE_SHARED_DIR", shared_str),
        ],
    )?;

    Ok(ClusterNodes {
        process_a,
        process_b,
        log_a,
        log_b,
    })
}

fn launch_node(binary: &Path, log_path: &Path, envs: &[(&str, &str)]) -> Result<ChildGuard> {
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
        .env("KXED_EXAMPLE_BROADCAST_TOKEN", BROADCAST_TOKEN)
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr));
    for (key, val) in envs {
        command.env(key, val);
    }
    command
        .spawn()
        .map(ChildGuard::new)
        .with_context(|| format!("could not launch cluster node {}", binary.display()))
}

pub fn force_cleanup(nodes: &mut ClusterNodes) {
    process::force_cleanup(&mut nodes.process_a);
    process::force_cleanup(&mut nodes.process_b);
}
