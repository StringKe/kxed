// 向本机实例发送任意信号只有 libc::kill，std 只提供 SIGKILL。
#![allow(unsafe_code)]

use super::ssh::Target;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

/// ssh 模式的 worker 在远端机器上；按 PID 发信号前先查出它所在的机器。
static REMOTE: Mutex<BTreeMap<u32, Arc<Target>>> = Mutex::new(BTreeMap::new());

/// 按 PID 发送 `-STOP`、`-CONT`、`-KILL` 或 `-TERM`；docker 模式要求控制器与实例共享 PID namespace。
pub fn signal(pid: u32, name: &str) -> Result<(), String> {
    let number = number(name)?;
    match remote(pid) {
        Some(target) => target.signal(pid, name, false),
        None => deliver(pid, number)?.map_err(|error| format!("kill {name} {pid}: {error}")),
    }
}

pub(super) fn kill_quietly(pid: u32) -> Result<(), String> {
    if let Some(target) = remote(pid) {
        return target.signal(pid, "-KILL", true);
    }
    match deliver(pid, number("-KILL")?)? {
        Err(error) if NO_SUCH_PROCESS.is_some() && error.raw_os_error() == NO_SUCH_PROCESS => {
            Ok(())
        }
        result => result.map_err(|error| format!("kill -KILL {pid}: {error}")),
    }
}

/// 不同机器可能分到相同 PID；账本与信号都按 PID 识别进程，重复时直接失败而不是混为一个进程。
pub(super) fn register(pid: u32, target: &Arc<Target>) -> Result<(), String> {
    let mut remote = REMOTE.lock().unwrap_or_else(PoisonError::into_inner);
    match remote.get(&pid) {
        Some(existing) if !Arc::ptr_eq(existing, target) => Err(format!(
            "pid {pid} on {} is already used by a worker on {}; give each host a disjoint PID range",
            target.host(),
            existing.host()
        )),
        _ => {
            remote.insert(pid, target.clone());
            Ok(())
        }
    }
}

pub(super) fn unregister(pid: u32, target: &Arc<Target>) {
    let mut remote = REMOTE.lock().unwrap_or_else(PoisonError::into_inner);
    if remote
        .get(&pid)
        .is_some_and(|existing| Arc::ptr_eq(existing, target))
    {
        remote.remove(&pid);
    }
}

fn remote(pid: u32) -> Option<Arc<Target>> {
    REMOTE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&pid)
        .cloned()
}

#[cfg(unix)]
const NO_SUCH_PROCESS: Option<i32> = Some(libc::ESRCH);
#[cfg(not(unix))]
const NO_SUCH_PROCESS: Option<i32> = None;

#[cfg(unix)]
fn number(name: &str) -> Result<i32, String> {
    match name {
        "-STOP" => Ok(libc::SIGSTOP),
        "-CONT" => Ok(libc::SIGCONT),
        "-KILL" => Ok(libc::SIGKILL),
        "-TERM" => Ok(libc::SIGTERM),
        _ => Err(format!("unsupported signal {name}")),
    }
}

#[cfg(not(unix))]
fn number(name: &str) -> Result<i32, String> {
    Err(format!("signal {name} requires a Unix host"))
}

#[cfg(unix)]
fn deliver(pid: u32, number: i32) -> Result<std::io::Result<()>, String> {
    let target = libc::pid_t::try_from(pid)
        .ok()
        .filter(|pid| *pid > 0)
        .ok_or_else(|| format!("invalid pid {pid}"))?;
    // pid 已校验为正数，kill 只作用于该进程本身，不会扩散到进程组。
    if unsafe { libc::kill(target, number) } == 0 {
        Ok(Ok(()))
    } else {
        Ok(Err(std::io::Error::last_os_error()))
    }
}

#[cfg(not(unix))]
fn deliver(pid: u32, _number: i32) -> Result<std::io::Result<()>, String> {
    Err(format!("kill {pid}: signals require a Unix host"))
}
