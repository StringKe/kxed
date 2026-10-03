// proc_pidinfo、sysconf 与 rlimit 只有 libc FFI，std 没有安全封装。
#![allow(unsafe_code)]

/// 进程此刻的内存与打开的描述符数；峰值 `ru_maxrss` 只增不减，判不出撤负载后的回落。
#[derive(Clone, Copy, Debug)]
pub struct Usage {
    pub memory_bytes: u64,
    pub fds: u64,
    pub threads: u64,
}

pub fn usage() -> Result<Usage, String> {
    Ok(Usage {
        memory_bytes: memory_bytes()?,
        fds: open_fds()?,
        threads: threads()?,
    })
}

#[cfg(target_os = "linux")]
fn threads() -> Result<u64, String> {
    let status =
        std::fs::read_to_string("/proc/self/status").map_err(|error| format!("status: {error}"))?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("Threads:"))
        .and_then(|value| value.trim().parse().ok())
        .ok_or_else(|| "status omitted Threads".into())
}

#[cfg(target_os = "macos")]
fn threads() -> Result<u64, String> {
    let mut info = std::mem::MaybeUninit::<libc::proc_taskinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_taskinfo>() as libc::c_int;
    // 返回值等于 size 时内核已写满 info。
    let written = unsafe {
        libc::proc_pidinfo(
            std::process::id() as libc::c_int,
            libc::PROC_PIDTASKINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if written != size {
        return Err(format!("proc_pidinfo: {}", std::io::Error::last_os_error()));
    }
    Ok(unsafe { info.assume_init() }.pti_threadnum as u64)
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

/// 同进程内的客户端与服务端每条连接占两个描述符；macOS 默认软上限只有 256。
pub fn raise_fd_limit(needed: u64) -> Result<(), String> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // getrlimit 只写入 limit。
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
        return Err(format!("getrlimit: {}", std::io::Error::last_os_error()));
    }
    if limit.rlim_cur >= needed {
        return Ok(());
    }
    if limit.rlim_max < needed {
        return Err(format!(
            "RLIMIT_NOFILE hard limit {} is below the {needed} descriptors this measurement needs",
            limit.rlim_max
        ));
    }
    let raised = libc::rlimit {
        rlim_cur: needed,
        rlim_max: limit.rlim_max,
    };
    // setrlimit 只读取 raised。
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raised) } != 0 {
        return Err(format!(
            "raising RLIMIT_NOFILE to {needed} failed (kern.maxfilesperproc may be lower): {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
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
