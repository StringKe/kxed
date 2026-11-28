use anyhow::{bail, ensure, Context, Result};
use std::net::{TcpListener, UdpSocket};
use std::process::Child;
use std::time::{Duration, Instant};

const CLEANUP_GRACE: Duration = Duration::from_secs(3);

pub fn require_ports_available(tcp: &[u16], udp: &[u16]) -> Result<()> {
    for port in tcp {
        TcpListener::bind(("127.0.0.1", *port))
            .with_context(|| format!("TCP port 127.0.0.1:{port} is unavailable"))?;
    }
    for port in udp {
        UdpSocket::bind(("127.0.0.1", *port))
            .with_context(|| format!("UDP port 127.0.0.1:{port} is unavailable"))?;
    }
    Ok(())
}

pub fn ensure_running(process: &mut Child, name: &str) -> Result<()> {
    if let Some(status) = process.try_wait()? {
        bail!("{name} exited early with {status}");
    }
    Ok(())
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn signal(process: &Child, signal: libc::c_int, name: &str) -> Result<()> {
    // SAFETY: kill 只接收 pid 与信号编号，不读写调用方内存；std 只提供 SIGKILL。
    let result = unsafe { libc::kill(process.id() as libc::pid_t, signal) };
    if result != 0 {
        return Err(std::io::Error::last_os_error())
            .with_context(|| format!("could not send {name}"));
    }
    Ok(())
}

#[cfg(unix)]
pub fn send_sigkill(process: &Child) -> Result<()> {
    signal(process, libc::SIGKILL, "SIGKILL")
}

#[cfg(not(unix))]
pub fn send_sigkill(_process: &Child) -> Result<()> {
    bail!("SIGKILL is unavailable")
}

#[cfg(unix)]
pub fn send_sigterm(process: &Child) -> Result<()> {
    signal(process, libc::SIGTERM, "SIGTERM")
}

#[cfg(not(unix))]
pub fn send_sigterm(_process: &Child) -> Result<()> {
    bail!("SIGTERM is unavailable")
}

pub fn stop_cleanly(process: &mut Child, timeout: Duration) -> Result<()> {
    ensure_running(process, "process")?;
    send_sigterm(process)?;
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(status) = process.try_wait()? {
            ensure!(status.success(), "SIGTERM returned {status}");
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    process.kill()?;
    process.wait()?;
    bail!("process did not exit cleanly within {}s", timeout.as_secs())
}

/// 断言 panic 或 `?` 提前返回时不会走到显式清理，由 Drop 收掉仍在运行的子进程，避免孤儿进程占住固定端口。
pub struct ChildGuard(Child);

impl ChildGuard {
    pub fn new(child: Child) -> Self {
        Self(child)
    }
}

impl std::ops::Deref for ChildGuard {
    type Target = Child;

    fn deref(&self) -> &Child {
        &self.0
    }
}

impl std::ops::DerefMut for ChildGuard {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        force_cleanup(&mut self.0);
    }
}

pub fn force_cleanup(process: &mut Child) {
    if process.try_wait().ok().flatten().is_some() {
        return;
    }
    let _ = send_sigterm(process);
    let deadline = Instant::now() + CLEANUP_GRACE;
    while Instant::now() < deadline {
        if process.try_wait().ok().flatten().is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = process.kill();
    let _ = process.wait();
}

#[cfg(all(test, unix))]
mod tests {
    use super::{force_cleanup, stop_cleanly};
    use std::process::{Child, Command};
    use std::time::Duration;

    fn shell(script: &str) -> Child {
        Command::new("sh").args(["-c", script]).spawn().unwrap()
    }

    #[test]
    fn a_process_that_handles_sigterm_stops_cleanly() {
        let mut process = shell("trap 'exit 0' TERM; while :; do sleep 0.05; done");
        std::thread::sleep(Duration::from_millis(200));
        stop_cleanly(&mut process, Duration::from_secs(5)).unwrap();
    }

    /// 不先 try_wait：退出后仍是未回收的 zombie，SIGTERM 能发送成功。
    #[test]
    fn a_process_that_already_exited_successfully_is_not_a_clean_shutdown() {
        let mut process = shell("exit 0");
        std::thread::sleep(Duration::from_millis(500));
        let error = stop_cleanly(&mut process, Duration::from_secs(5)).unwrap_err();
        assert!(error.to_string().contains("exited early"), "{error:#}");
    }

    #[test]
    fn a_process_that_ignores_sigterm_fails_and_is_reaped() {
        let mut process = shell("trap '' TERM; while :; do sleep 0.05; done");
        std::thread::sleep(Duration::from_millis(200));
        let error = stop_cleanly(&mut process, Duration::from_millis(300)).unwrap_err();
        assert!(error.to_string().contains("did not exit"), "{error:#}");
        assert!(process.try_wait().unwrap().is_some());
    }

    #[test]
    fn force_cleanup_kills_a_process_that_ignores_sigterm() {
        let mut process = shell("trap '' TERM; while :; do sleep 0.05; done");
        std::thread::sleep(Duration::from_millis(200));
        force_cleanup(&mut process);
        assert!(process.try_wait().unwrap().is_some());
    }

    #[test]
    #[allow(unsafe_code)]
    fn dropping_a_child_guard_reaps_a_running_process() {
        let process = shell("while :; do sleep 0.05; done");
        let pid = process.id() as libc::pid_t;
        drop(super::ChildGuard::new(process));
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    }
}
