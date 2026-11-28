//! 整机暂停：只有 ssh 放置且主机是带 QMP 的虚拟机时才能做，hypervisor 暂停整个 guest，而不是单个进程。
//! 另含实例之间墙钟误差上界的实测入口。

use super::{Launcher, Mode};

impl Launcher {
    /// 不能暂停整机时返回原因，编排据此把整机暂停场景记为 SKIP。
    pub fn suspend_unsupported(&self) -> Option<String> {
        match &self.mode {
            Mode::Ssh(config) => config.machine().err(),
            Mode::Local | Mode::Docker(..) => {
                Some("whole-machine suspend needs the ssh launcher on virtual machine hosts".into())
            }
        }
    }

    /// 暂停实例所在的整台机器：内核、全部进程与 guest 时钟一起冻结，网络上表现为主机静默。
    pub fn suspend_machine(&self, index: usize) -> Result<(), String> {
        match &self.mode {
            Mode::Ssh(config) => config.machine()?.stop(index),
            Mode::Local | Mode::Docker(..) => Err("whole-machine suspend needs ssh".into()),
        }
    }

    /// 实例之间按墙钟时间戳比较先后的误差上界：docker 的容器共用一个内核时钟，ssh 的各主机由控制器实测。
    pub fn clock_error_bound(&self) -> Result<std::time::Duration, String> {
        match &self.mode {
            Mode::Ssh(config) => config.clock_error_bound(),
            Mode::Docker(..) => Ok(std::time::Duration::ZERO),
            Mode::Local => Ok(std::time::Duration::ZERO),
        }
    }

    pub fn resume_machine(&self, index: usize) -> Result<(), String> {
        match &self.mode {
            Mode::Ssh(config) => config.machine()?.cont(index),
            Mode::Local | Mode::Docker(..) => Err("whole-machine suspend needs ssh".into()),
        }
    }
}
