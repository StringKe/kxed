use super::client::{BODY_IDLE, BODY_TOTAL, HANDLER};
use crate::support::{ports::Ports, process::ChildGuard, smoke_ports::SmokePorts};
use anyhow::{bail, Context, Result};
use std::fs::File;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const READY_LIMIT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(20);

pub fn launch(binary: &Path, shared: &Path, logs: &Path) -> Result<(ChildGuard, u16)> {
    let mut ports = Ports::new()?;
    let binds = SmokePorts {
        http: ports.tcp()?,
        tcp: ports.tcp()?,
        udp: ports.udp()?,
        cluster: ports.tcp()?,
        gossip: ports.udp()?,
    };
    drop(ports);
    let log = File::create(logs)?;
    let mut command = Command::new(binary);
    command
        .current_dir(logs.parent().context("log parent")?)
        .env_clear()
        .envs(binds.bind_env(false))
        .env("KXED_ENV", "testing")
        .env("KXED__FABRIC__PLACEMENT__QUORUM", "1")
        .env("KXED__TASKS__STORAGE__URL", "sqlite::memory:")
        .env("KXED__LIVECELL_CLUSTER__SHARED_DIR", shared)
        .env(
            "KXED__LIVECELL_CLUSTER__UPLOAD_TOKEN_SECRET",
            "livecell-slow-disk-upload-token-secret",
        )
        .env("KXED__SERVER__HTTP__BODY_IDLE_TIMEOUT", duration(BODY_IDLE))
        .env("KXED__SERVER__HTTP__BODY_TIMEOUT", duration(BODY_TOTAL))
        .env("KXED__SERVER__HTTP__HANDLER_TIMEOUT", duration(HANDLER))
        .stdout(Stdio::from(log.try_clone()?))
        .stderr(Stdio::from(log));
    Ok((ChildGuard::new(command.spawn()?), binds.http))
}

fn duration(value: Duration) -> String {
    format!("{}ms", value.as_millis())
}

pub fn until(mut probe: impl FnMut() -> Result<bool>, label: &str) -> Result<()> {
    let deadline = Instant::now() + READY_LIMIT;
    while Instant::now() < deadline {
        if probe()? {
            return Ok(());
        }
        std::thread::sleep(POLL);
    }
    bail!("{label} did not settle within {READY_LIMIT:?}")
}

pub fn blocked_writer(pid: u32, expected: usize) -> Result<bool> {
    let mut waiting = Vec::new();
    for task in std::fs::read_dir(format!("/proc/{pid}/task"))? {
        let path = task?.path();
        let Ok(stat) = std::fs::read_to_string(path.join("stat")) else {
            continue;
        };
        let state = stat
            .rsplit_once(") ")
            .and_then(|(_, rest)| rest.chars().next());
        if state != Some('D') {
            continue;
        }
        let channel = std::fs::read_to_string(path.join("wchan"))?;
        if channel.contains("sb_start_write")
            || channel.contains("frozen")
            || channel.contains("percpu_rwsem_wait")
        {
            waiting.push(format!(
                "task={} state=D wchan={}",
                path.display(),
                channel.trim()
            ));
        }
    }
    if waiting.len() >= expected {
        println!(
            "PASS: frozen writers pid={pid} count={} {}",
            waiting.len(),
            waiting.join("; ")
        );
        Ok(true)
    } else {
        Ok(false)
    }
}
