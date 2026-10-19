use crate::protocol::{self, http};
use crate::support::{
    self,
    process::{ensure_running, force_cleanup, stop_cleanly, ChildGuard},
};
use anyhow::{bail, ensure, Context, Result};
use std::fs::File;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

const EXAMPLE: &str = "kxed-example-livecell-foundation";
const ENGINE: &str = "plugins/livecell/engine";

/// 用真实 Chrome 跑 `e2e/` 回归：foundation example 的全部页面在亮、暗与移动三种模式下
/// 不得有脚本错误、失败请求、横向溢出与 axe 违规；交互与 runtime 预算见 `e2e/interactions.test.mjs`，
/// SDUI 交互组件见 `e2e/widgets.test.mjs`。
pub fn run() -> Result<()> {
    if !cfg!(unix) {
        bail!("browser-regression requires POSIX SIGTERM semantics");
    }
    let root = support::workspace_root();
    let binary = build()?;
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
    let result = (|| {
        protocol::retry("livecell-foundation HTTP", Duration::from_secs(30), || {
            ensure_running(&mut process, EXAMPLE)?;
            let response = http::request_to("127.0.0.1", port, "127.0.0.1", "GET", "/", None)?;
            ensure!(response.status == 200, "/ returned {}", response.status);
            Ok(())
        })?;
        support::run(
            Command::new("vp")
                .current_dir(root.join(ENGINE))
                .env(
                    "KXED_TEST_BROWSER_BASE_URL",
                    format!("http://127.0.0.1:{port}"),
                )
                .args(["test", "run", "--config", "e2e/vite.config.ts"]),
        )?;
        ensure_running(&mut process, EXAMPLE)?;
        stop_cleanly(&mut process, Duration::from_secs(20))
    })();
    if let Err(error) = result {
        force_cleanup(&mut process);
        eprintln!("{}", support::failure_log_tail(&log));
        return Err(error);
    }
    println!("PASS: browser regression against {EXAMPLE}");
    Ok(())
}

pub(super) fn build() -> Result<PathBuf> {
    let root = support::workspace_root();
    support::run(
        Command::new("cargo")
            .current_dir(&root)
            .args(["build", "--locked", "-p", EXAMPLE]),
    )?;
    Ok(support::target_directory(&root)?
        .join("debug")
        .join(EXAMPLE))
}
