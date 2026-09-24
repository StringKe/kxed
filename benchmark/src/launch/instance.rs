use super::docker::Registry;
use super::signal;
use super::ssh::Target;
use std::io;
use std::process::{ExitStatus, Output};
use std::sync::Arc;
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout};

pub(super) struct Container {
    pub registry: Arc<Registry>,
    pub name: String,
    pub generation: u64,
}

pub(super) enum Isolation {
    Container(Container),
    Remote(Arc<Target>),
}

/// 一个被测实例：local 模式是 worker 进程本身，docker 与 ssh 模式是 `docker run` 或 `ssh` 客户端。
/// 杀掉客户端不会停止远端进程，所以隔离模式的身份与信号都落在 worker 自报的 PID 上。
pub struct Instance {
    child: Option<Child>,
    spawned: Option<u32>,
    worker_pid: Option<u32>,
    isolation: Option<Isolation>,
}

impl Instance {
    pub(super) fn new(child: Child, isolation: Option<Isolation>) -> Self {
        Self {
            spawned: child.id(),
            child: Some(child),
            worker_pid: None,
            isolation,
        }
    }

    /// 本进程直接拉起的子进程 PID：local 模式即 worker，隔离模式是客户端。
    pub fn id(&self) -> Option<u32> {
        self.spawned
    }

    pub fn worker_pid(&self) -> Option<u32> {
        if self.isolation.is_some() {
            self.worker_pid
        } else {
            self.id()
        }
    }

    /// local 模式要求自报 PID 与子进程一致；隔离模式按自报 PID 发信号，ssh 模式同时登记所在机器。
    pub fn identify(&mut self, reported: u32) -> Result<u32, String> {
        let Some(isolation) = &self.isolation else {
            return if self.id() == Some(reported) {
                Ok(reported)
            } else {
                Err(format!(
                    "worker reported pid {reported}, spawned pid {:?}",
                    self.id()
                ))
            };
        };
        match self.worker_pid {
            _ if reported == 0 => Err("worker reported pid 0".into()),
            Some(known) if known != reported => Err(format!(
                "worker pid changed from {known} to {reported} inside one instance"
            )),
            Some(_) => Ok(reported),
            None => {
                if let Isolation::Remote(target) = isolation {
                    signal::register(reported, target)?;
                }
                self.worker_pid = Some(reported);
                Ok(reported)
            }
        }
    }

    pub fn stdin(&mut self) -> Option<ChildStdin> {
        self.child.as_mut()?.stdin.take()
    }

    pub fn stdout(&mut self) -> Option<ChildStdout> {
        self.child.as_mut()?.stdout.take()
    }

    pub fn stderr(&mut self) -> Option<ChildStderr> {
        self.child.as_mut()?.stderr.take()
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        let status = self.live()?.try_wait()?;
        if status.is_some() {
            self.exited();
        }
        Ok(status)
    }

    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        let status = self.live()?.wait().await?;
        self.exited();
        Ok(status)
    }

    /// 回收后实例仍保留，随后还能用 `identify` 核对输出里的自报 PID。
    pub async fn wait_with_output(&mut self) -> io::Result<Output> {
        let child = self.child.take().ok_or_else(reaped)?;
        let output = child.wait_with_output().await?;
        self.exited();
        Ok(output)
    }

    /// 隔离模式先确认客户端仍在，客户端已退出说明远端进程已结束，此时 PID 可能已被复用。
    pub fn start_kill(&mut self) -> Result<(), String> {
        if self.isolation.is_none() {
            return self
                .live()
                .and_then(Child::start_kill)
                .map_err(|error| error.to_string());
        }
        if self
            .try_wait()
            .map_err(|error| error.to_string())?
            .is_some()
        {
            return Ok(());
        }
        match (self.worker_pid, &self.isolation) {
            (Some(pid), _) => signal::kill_quietly(pid),
            (None, Some(Isolation::Container(container))) => {
                container
                    .registry
                    .release(&container.name, container.generation);
                Ok(())
            }
            // 尚未自报 PID 时只能断开 ssh；worker 读到 stdin 关闭后退出，残留进程由下次启动清理。
            (None, _) => self
                .live()
                .and_then(Child::start_kill)
                .map_err(|error| error.to_string()),
        }
    }

    fn live(&mut self) -> io::Result<&mut Child> {
        self.child.as_mut().ok_or_else(reaped)
    }

    fn exited(&mut self) {
        match (&self.isolation, self.worker_pid) {
            (Some(Isolation::Container(container)), _) => container
                .registry
                .exited(&container.name, container.generation),
            (Some(Isolation::Remote(target)), Some(pid)) => signal::unregister(pid, target),
            _ => {}
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        let running = self
            .child
            .as_mut()
            .is_some_and(|child| matches!(child.try_wait(), Ok(None)));
        match self.isolation.take() {
            Some(Isolation::Container(container)) => container
                .registry
                .release(&container.name, container.generation),
            Some(Isolation::Remote(target)) => {
                if let Some(pid) = self.worker_pid {
                    if running {
                        let _ = target.signal(pid, "-KILL", true);
                    }
                    signal::unregister(pid, &target);
                }
            }
            None => {}
        }
    }
}

fn reaped() -> io::Error {
    io::Error::other("instance was already reaped")
}
