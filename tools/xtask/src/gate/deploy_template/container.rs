use super::IMAGE;
use crate::protocol::http;
use crate::support;
use anyhow::{bail, Context, Result};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MANAGEMENT_PORT: &str = "9090/tcp";
const READY_TIMEOUT: Duration = Duration::from_secs(60);

/// 运行时环境由变体给出：默认写法显式承认不带 SecurityPlugin，注册了它的写明来源地址策略。
pub(super) fn run_args(container: &str, env: &str) -> Vec<String> {
    [
        "run",
        "--detach",
        "--name",
        container,
        "--env",
        env,
        "--publish",
        "127.0.0.1::9090/tcp",
        IMAGE,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

/// 启动镜像并等到 `/readyz` 200；容器与镜像在返回前删除。
pub(super) fn serve_ready(container: &str, env: &str, label: &str) -> Result<()> {
    let cleanup = Cleanup(container.to_owned());
    support::run(Command::new("docker").args(run_args(&cleanup.0, env)))?;
    let port = published_port(&cleanup.0)?;
    wait_ready(&cleanup.0, port, label)
}

fn published_port(container: &str) -> Result<u16> {
    let mut port = Command::new("docker");
    port.args(["port", container, MANAGEMENT_PORT]);
    let output = support::output(&mut port)?;
    let text = String::from_utf8_lossy(&output.stdout);
    let address = text
        .lines()
        .next()
        .context("container published no 9090 port")?;
    address
        .rsplit(':')
        .next()
        .unwrap_or_default()
        .parse()
        .with_context(|| format!("unexpected docker port output {address:?}"))
}

fn wait_ready(container: &str, port: u16, label: &str) -> Result<()> {
    let deadline = Instant::now() + READY_TIMEOUT;
    while Instant::now() < deadline {
        let ready = http::request_to("127.0.0.1", port, "127.0.0.1", "GET", "/readyz", None);
        if ready.is_ok_and(|response| response.status == 200) {
            println!(
                "PASS: the Dockerfile template builds my-app ({label}), which reports /readyz 200"
            );
            return Ok(());
        }
        if !running(container) {
            print_logs(container);
            bail!("{container} exited before /readyz returned 200");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    print_logs(container);
    bail!(
        "{container} did not report /readyz 200 within {}s",
        READY_TIMEOUT.as_secs()
    )
}

fn running(container: &str) -> bool {
    let state = ["container", "inspect", "--format", "{{.State.Running}}"];
    Command::new("docker")
        .args(state)
        .arg(container)
        .output()
        .is_ok_and(|output| String::from_utf8_lossy(&output.stdout).trim() == "true")
}

fn print_logs(container: &str) {
    let _ = Command::new("docker")
        .args(["logs", "--tail", "50", container])
        .status();
}

/// 成功与失败都删容器与镜像；BuildKit 缓存保留，下一次构建复用。
struct Cleanup(String);

impl Drop for Cleanup {
    fn drop(&mut self) {
        for args in [
            vec!["container", "rm", "--force", "--volumes", self.0.as_str()],
            vec!["image", "rm", "--force", IMAGE],
        ] {
            let _ = Command::new("docker")
                .args(args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}
