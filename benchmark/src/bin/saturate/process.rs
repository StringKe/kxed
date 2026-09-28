/// 进程此刻的内存与打开的描述符数；峰值 `ru_maxrss` 只增不减，判不出撤负载后的回落。
#[derive(Clone, Copy, Debug)]
pub(crate) struct Usage {
    pub memory_bytes: u64,
    pub fds: u64,
}

pub(crate) fn usage() -> Result<Usage, String> {
    Ok(Usage {
        memory_bytes: memory_bytes()?,
        fds: open_fds()?,
    })
}

#[cfg(target_os = "linux")]
fn memory_bytes() -> Result<u64, String> {
    let statm =
        std::fs::read_to_string("/proc/self/statm").map_err(|error| format!("statm: {error}"))?;
    let pages = statm
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or("statm omitted resident pages")?;
    // sysconf 不改写任何状态，失败时返回 -1。
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    u64::try_from(page)
        .map(|page| pages * page)
        .map_err(|_| "sysconf(_SC_PAGESIZE) failed".into())
}

/// macOS 的 resident size 把 malloc 已释放、尚未被系统回收的页也算在内，高频分配下只增不减；
/// `phys_footprint` 扣掉这部分，与 Activity Monitor 的内存列一致。
#[cfg(target_os = "macos")]
fn memory_bytes() -> Result<u64, String> {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::uninit();
    // 返回 0 时内核已写满 info。
    let status = unsafe {
        libc::proc_pid_rusage(
            std::process::id() as libc::c_int,
            libc::RUSAGE_INFO_V2,
            info.as_mut_ptr().cast(),
        )
    };
    if status != 0 {
        return Err(format!(
            "proc_pid_rusage: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(unsafe { info.assume_init() }.ri_phys_footprint)
}

#[cfg(target_os = "linux")]
const FD_DIR: &str = "/proc/self/fd";
#[cfg(target_os = "macos")]
const FD_DIR: &str = "/dev/fd";

fn open_fds() -> Result<u64, String> {
    let entries = std::fs::read_dir(FD_DIR).map_err(|error| format!("{FD_DIR}: {error}"))?;
    // read_dir 自身占用一个描述符，计数时扣掉。
    Ok((entries.count() as u64).saturating_sub(1))
}
