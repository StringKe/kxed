use crate::fly_cluster::{self, spawn};
use crate::protocol::{self, http};
use crate::support::{
    self,
    process::{ensure_running, force_cleanup, stop_cleanly, ChildGuard},
};
use anyhow::{bail, ensure, Context, Result};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const EXAMPLE: &str = "kxed-example-livecell-foundation";
const FLY_TENANT: &str = "kxed-example-fly-tenant";
const ENGINE: &str = "plugins/livecell/engine";

/// 用真实 Chrome 跑 `e2e/` 回归：foundation example 的全部页面在亮、暗与移动三种模式下
/// 不得有脚本错误、失败请求、横向溢出与 axe 违规；交互与 runtime 预算见 `e2e/interactions.test.mjs`，
/// SDUI 交互组件见 `e2e/widgets.test.mjs`，fly-tenant 的成员页与用户管理页见 `e2e/fly-accounts.test.mjs`。
pub fn run() -> Result<()> {
    if !cfg!(unix) {
        bail!("browser-regression requires POSIX SIGTERM semantics");
    }
    let root = support::workspace_root();
    let binary = build()?;
    let fly_binary = build_example(&root, FLY_TENANT)?;
    let port = support::ports::Ports::new()?.tcp()?;
    let temporary = tempfile::Builder::new()
        .prefix("kxed-browser-regression-")
        .tempdir()?;
    let log = temporary.path().join("process.log");
    let stdout = File::create(&log)?;
    let mut process = Command::new(&binary)
        .current_dir(temporary.path())
        .env("KXED__SERVER__HTTP__BIND", format!("127.0.0.1:{port}"))
        .stdout(Stdio::from(stdout.try_clone()?))
        .stderr(Stdio::from(stdout))
        .spawn()
        .map(ChildGuard::new)
        .with_context(|| format!("could not launch {}", binary.display()))?;
    let fly_directory = temporary.path().join("fly-tenant");
    std::fs::create_dir(&fly_directory)?;
    let fly_password = fly_cluster::random_hex::<18>()?;
    let mut fly = None;
    let result = (|| {
        let cluster = fly.insert(start_fly_tenant(
            &fly_binary,
            &fly_directory,
            &fly_password,
        )?);
        protocol::retry("livecell-foundation HTTP", Duration::from_secs(30), || {
            ensure_running(&mut process, EXAMPLE)?;
            let response = http::request_to("127.0.0.1", port, "127.0.0.1", "GET", "/", None)?;
            ensure!(response.status == 200, "/ returned {}", response.status);
            Ok(())
        })?;
        fly_cluster::wait_ready(cluster, 1)?;
        support::run(
            Command::new("vp")
                .current_dir(root.join(ENGINE))
                .env(
                    "KXED_TEST_BROWSER_BASE_URL",
                    format!("http://127.0.0.1:{port}"),
                )
                .env(
                    "KXED_TEST_FLY_BASE_URL",
                    format!("http://127.0.0.1:{}", cluster.nodes[0].http),
                )
                .env("KXED_TEST_FLY_SEED_PASSWORD", &fly_password)
                .args(["test", "run", "--config", "e2e/vite.config.ts"]),
        )?;
        ensure_running(&mut process, EXAMPLE)?;
        stop_cleanly(&mut process, Duration::from_secs(20))?;
        cluster.shutdown()
    })();
    if let Err(error) = result {
        force_cleanup(&mut process);
        eprintln!("{}", support::failure_log_tail(&log));
        if let Some(cluster) = fly.as_mut() {
            cluster.cleanup();
            for log in cluster.logs() {
                eprintln!(
                    "=== {} ===\n{}",
                    log.display(),
                    support::failure_log_tail(&log)
                );
            }
        }
        return Err(error);
    }
    println!("PASS: browser regression against {EXAMPLE} and {FLY_TENANT}");
    Ok(())
}

/// 成员页与用户管理页要写过种子的库：与 fly-cluster 相同，先迁移、写种子账户，再起一个进程。
fn start_fly_tenant(binary: &Path, directory: &Path, password: &str) -> Result<spawn::Cluster> {
    let env = vec![
        (
            "KXED__FLY_TENANT__SEED_PASSWORD".to_owned(),
            password.to_owned(),
        ),
        (
            "KXED__FLY__ACCOUNTS__TOTP_KEY".to_owned(),
            fly_cluster::random_hex::<32>()?,
        ),
    ];
    let database = spawn::sqlite_url(directory);
    spawn::seed(binary, directory, &database, &env)?;
    spawn::Cluster::start(binary, directory, 1, database, env)
}

pub(super) fn build() -> Result<PathBuf> {
    build_example(&support::workspace_root(), EXAMPLE)
}

fn build_example(root: &Path, package: &str) -> Result<PathBuf> {
    support::run(
        Command::new("cargo")
            .current_dir(root)
            .args(["build", "--locked", "-p", package]),
    )?;
    Ok(support::target_directory(root)?.join("debug").join(package))
}
