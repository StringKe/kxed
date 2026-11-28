use super::layout::{self, Guest};
use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// guest 每次从空盘重建都会换主机密钥，不能让 known_hosts 把重建后的 guest 拒之门外。
fn options() -> Vec<String> {
    [
        "-i",
        &layout::private_key().display().to_string(),
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=5",
        "-o",
        "StrictHostKeyChecking=no",
        "-o",
        "UserKnownHostsFile=/dev/null",
        "-o",
        "LogLevel=ERROR",
    ]
    .map(str::to_owned)
    .into()
}

const DESTINATION: &str = "kxed@127.0.0.1";

fn base(guest: Guest) -> Command {
    let mut command = Command::new("ssh");
    command
        .args(options())
        .args(["-p", &guest.ssh_port().to_string()])
        .arg(DESTINATION);
    command
}

/// 远端命令由 guest 的登录 shell 解析，调用方自己负责引号。
pub fn exec(guest: Guest, remote: &str) -> Result<Output> {
    base(guest)
        .arg(remote)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("ssh {}", guest.name))
}

pub fn run(guest: Guest, remote: &str) -> Result<String> {
    let output = exec(guest, remote)?;
    if !output.status.success() {
        bail!(
            "{} `{remote}` failed: {}",
            guest.name,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// 前台运行并把输出原样转发，返回远端是否成功；场景脚本的输出由调用方解析。
pub fn stream(guest: Guest, remote: &str) -> Result<(bool, String)> {
    use std::io::{BufRead, BufReader};
    let mut child = base(guest)
        .arg("-T")
        .arg(remote)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .with_context(|| format!("ssh {}", guest.name))?;
    let stdout = child.stdout.take().context("stdout is piped")?;
    let mut lines = Vec::new();
    for line in BufReader::new(stdout).lines() {
        let line = line?;
        println!("{line}");
        lines.push(line);
    }
    Ok((child.wait()?.success(), lines.join("\n")))
}

pub fn copy(guest: Guest, local: &Path, remote: &str) -> Result<()> {
    let mut command = Command::new("scp");
    command
        .args(options())
        .args(["-P", &guest.ssh_port().to_string()])
        .arg(local)
        .arg(format!("{DESTINATION}:{remote}"));
    crate::support::run(&mut command)
}

pub fn wait_ready(guest: Guest, limit: Duration) -> Result<()> {
    let deadline = Instant::now() + limit;
    loop {
        if exec(
            guest,
            "cloud-init status --wait >/dev/null 2>&1; test -d /opt/kxed",
        )
        .is_ok_and(|output| output.status.success())
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!(
                "{} did not finish cloud-init within {limit:?}; see {}",
                guest.name,
                super::qemu::console(guest).display()
            );
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}
