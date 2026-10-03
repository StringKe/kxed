use kxed::serde::{Deserialize, Serialize};
use std::fmt;

const UNKNOWN: &str = "unknown";

/// 结果所依赖的硬件画像；画像不同的两次运行，绝对吞吐不可互比。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub struct HostProfile {
    pub os: String,
    pub arch: String,
    pub cpus: usize,
    pub product: String,
    pub launcher: String,
    /// ssh 放置时被测进程所在主机的画像；本机放置为 None。
    pub workers: Option<Box<HostProfile>>,
}

impl HostProfile {
    pub fn local() -> Self {
        Self {
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            cpus: std::thread::available_parallelism().map_or(1, usize::from),
            product: local_product(),
            launcher: "local".to_string(),
            workers: None,
        }
    }

    pub fn with_launcher(mut self, launcher: &str) -> Self {
        self.launcher = launcher.to_string();
        self
    }

    pub fn with_cpus(mut self, cpus: usize) -> Self {
        self.cpus = cpus;
        self
    }

    pub fn with_workers(mut self, workers: HostProfile) -> Self {
        self.workers = Some(Box::new(workers));
        self
    }

    /// 实际运行被测进程的主机：ssh 放置时是远端，其余是本机。
    pub fn measured(&self) -> &HostProfile {
        self.workers.as_deref().unwrap_or(self)
    }
}

impl fmt::Display for HostProfile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}/{}/{} vCPU/{} launcher={}",
            self.product, self.arch, self.cpus, self.os, self.launcher
        )?;
        if let Some(workers) = &self.workers {
            write!(formatter, " workers=[{workers}]")?;
        }
        Ok(())
    }
}

/// EC2 Nitro 的 DMI product_name 就是实例类型；macOS 用 hw.model。取不到时记 unknown，比较时按画像不同处理。
fn local_product() -> String {
    let product = if cfg!(target_os = "linux") {
        std::fs::read_to_string("/sys/devices/virtual/dmi/id/product_name").ok()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("sysctl")
            .args(["-n", "hw.model"])
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        None
    };
    product
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| UNKNOWN.to_string())
}
