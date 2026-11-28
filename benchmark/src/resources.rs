// getrusage 只有 libc FFI，std 没有安全封装。
#![allow(unsafe_code)]

use kxed::prelude::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Sample {
    pub pid: u32,
    pub cpu_micros: u64,
    pub peak_rss_bytes: u64,
    /// 缺页与上下文切换的累计：1 vCPU 上区分「客户端与服务端穿插」（nivcsw）和「内存增长」（minflt）。
    #[serde(default)]
    pub minor_faults: u64,
    #[serde(default)]
    pub voluntary_switches: u64,
    #[serde(default)]
    pub involuntary_switches: u64,
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub fn capture() -> Result<Sample, String> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // 成功返回才允许读取由内核初始化的 rusage。
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
        return Err(format!("getrusage: {}", std::io::Error::last_os_error()));
    }
    let usage = unsafe { usage.assume_init() };
    let cpu_micros = (usage.ru_utime.tv_sec as u64 + usage.ru_stime.tv_sec as u64) * 1_000_000
        + usage.ru_utime.tv_usec as u64
        + usage.ru_stime.tv_usec as u64;
    #[cfg(target_os = "macos")]
    let peak_rss_bytes = usage.ru_maxrss as u64;
    #[cfg(target_os = "linux")]
    let peak_rss_bytes = usage.ru_maxrss as u64 * 1024;
    Ok(Sample {
        pid: std::process::id(),
        cpu_micros,
        peak_rss_bytes,
        minor_faults: usage.ru_minflt as u64,
        voluntary_switches: usage.ru_nvcsw as u64,
        involuntary_switches: usage.ru_nivcsw as u64,
    })
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn capture() -> Result<Sample, String> {
    Err("process resource measurement requires macOS or Linux".into())
}
