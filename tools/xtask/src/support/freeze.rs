//! SQLite 的锁是进程持有的 POSIX 记录锁，冻结持写锁的进程会让其余进程的写入一直等到 SIGCONT；场景要冻结的是 kxed 进程，
//! 所以 SIGSTOP 之后查写锁（Linux 读 `/proc/locks`，macOS 用 `F_GETLK`），持写锁就 SIGCONT 片刻再冻结。
//! 与 `crates/kxed/src/testing/freeze.rs` 是同一实现：xtask 不依赖 framework crate，否则每次 `cargo xtask` 都要先编译整个 facade；改一处同步另一处。

use anyhow::{bail, Context, Result};
#[cfg(any(target_os = "linux", test))]
use std::collections::BTreeSet;
#[cfg(target_os = "linux")]
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::{Duration, Instant};

const ATTEMPTS: u32 = 200;

/// 冻结 `pid`，直到它不持有 `database` 及其 `-wal`、`-shm` 上的写锁。Linux 与 macOS 之外的系统直接冻结。
pub fn stop_outside_write_lock(pid: u32, database: &Path) -> Result<()> {
    let watched = watch(database)?;
    for retried in 0..ATTEMPTS {
        send(pid, libc::SIGSTOP, "SIGSTOP")?;
        if !cfg!(any(target_os = "linux", target_os = "macos")) {
            return Ok(());
        }
        wait_stopped(pid)?;
        if !holds_write_lock(pid, &watched)? {
            if retried > 0 {
                println!(
                    "sigstop pid={pid} retried {retried} times until it held no write lock on {}",
                    database.display()
                );
            }
            return Ok(());
        }
        send(pid, libc::SIGCONT, "SIGCONT")?;
        std::thread::sleep(Duration::from_millis(20));
    }
    bail!(
        "pid {pid} held a write lock on {} at each of {ATTEMPTS} stops",
        database.display()
    )
}

#[cfg(target_os = "linux")]
type Watched = BTreeSet<u64>;
/// 关闭 fd 会释放本进程在该文件上的全部 POSIX 锁；xtask 自己不连集群的库，可以随开随关。
#[cfg(not(target_os = "linux"))]
type Watched = Vec<std::fs::File>;

/// 一个库文件都查不到时无从判断写锁，报错而不是盲目冻结。
fn watch(database: &Path) -> Result<Watched> {
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        return Ok(Watched::default());
    }
    let watched: Watched = ["", "-wal", "-shm"]
        .iter()
        .filter_map(|suffix| {
            let mut path = database.as_os_str().to_owned();
            path.push(suffix);
            #[cfg(target_os = "linux")]
            return std::fs::metadata(path).ok().map(|metadata| metadata.ino());
            #[cfg(not(target_os = "linux"))]
            return std::fs::File::open(path).ok();
        })
        .collect();
    if watched.is_empty() {
        bail!(
            "cannot inspect write locks: {} and its -wal, -shm files do not exist",
            database.display()
        );
    }
    Ok(watched)
}

#[cfg(target_os = "linux")]
fn holds_write_lock(pid: u32, inodes: &Watched) -> Result<bool> {
    let locks = std::fs::read_to_string("/proc/locks").context("could not read /proc/locks")?;
    Ok(listed_write_lock(&locks, pid, inodes))
}

/// 以读锁探测只会撞上写锁。POSIX 不规定多个冲突锁里返回哪一个，命中其他进程的锁时继续探它两侧的区间。
#[cfg(not(target_os = "linux"))]
#[allow(unsafe_code)]
fn holds_write_lock(pid: u32, files: &Watched) -> Result<bool> {
    use std::os::fd::AsRawFd;
    for file in files {
        let mut ranges: Vec<(libc::off_t, libc::off_t)> = vec![(0, 0)];
        while let Some((start, len)) = ranges.pop() {
            let mut lock = libc::flock {
                l_start: start,
                l_len: len,
                l_pid: 0,
                l_type: libc::F_RDLCK,
                l_whence: libc::SEEK_SET as _,
            };
            // SAFETY: fd 由 `file` 持有到调用结束，`lock` 是本栈帧上的 flock，F_GETLK 只写回这一个结构体。
            if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut lock) } == -1 {
                return Err(std::io::Error::last_os_error()).context("F_GETLK failed");
            }
            if lock.l_type == libc::F_UNLCK {
                continue;
            }
            if u32::try_from(lock.l_pid) == Ok(pid) {
                return Ok(true);
            }
            if lock.l_start > start {
                ranges.push((start, lock.l_start - start));
            }
            let end = (len != 0).then_some(start + len);
            let after = (lock.l_len != 0).then_some(lock.l_start + lock.l_len);
            match (after, end) {
                (Some(after), None) => ranges.push((after, 0)),
                (Some(after), Some(end)) if after < end => ranges.push((after, end - after)),
                _ => {}
            }
        }
    }
    Ok(false)
}

/// `/proc/locks` 每行形如 `8: POSIX  ADVISORY  WRITE 3326619 00:81:196048790 120 120`；`->` 行是排队等锁的请求，不算持有。
#[cfg(any(target_os = "linux", test))]
fn listed_write_lock(locks: &str, pid: u32, inodes: &BTreeSet<u64>) -> bool {
    let pid = pid.to_string();
    locks.lines().any(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        fields.get(1) == Some(&"POSIX")
            && fields.get(3) == Some(&"WRITE")
            && fields.get(4) == Some(&pid.as_str())
            && fields
                .get(5)
                .and_then(|device| device.rsplit(':').next())
                .and_then(|inode| inode.parse().ok())
                .is_some_and(|inode| inodes.contains(&inode))
    })
}

/// kill 返回时信号可能还没生效，进程进入停止状态之后读到的锁才不会再变。
fn wait_stopped(pid: u32) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !stopped(pid)? {
        if Instant::now() >= deadline {
            bail!("pid {pid} did not stop within 5s of SIGSTOP");
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn stopped(pid: u32) -> Result<bool> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .with_context(|| format!("could not read the state of pid {pid}"))?;
    Ok(stat
        .rsplit(')')
        .next()
        .and_then(|rest| rest.split_whitespace().next())
        == Some("T"))
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn stopped(pid: u32) -> Result<bool> {
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: proc_bsdinfo 只含整数与字节数组，全零是合法值；proc_pidinfo 最多写入 `size` 字节。
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let written = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDTBSDINFO,
            0,
            (&raw mut info).cast(),
            size,
        )
    };
    if written != size {
        return Err(std::io::Error::last_os_error())
            .with_context(|| format!("could not read the state of pid {pid}"));
    }
    Ok(info.pbi_status == libc::SSTOP)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn stopped(_: u32) -> Result<bool> {
    Ok(true)
}

#[allow(unsafe_code)]
fn send(pid: u32, signal: libc::c_int, name: &str) -> Result<()> {
    // SAFETY: kill 只接收 pid 与信号编号，不读写调用方内存。
    let result = unsafe { libc::kill(pid as libc::pid_t, signal) };
    if result != 0 {
        return Err(std::io::Error::last_os_error())
            .with_context(|| format!("could not send {name} to pid {pid}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::listed_write_lock;
    use std::collections::BTreeSet;

    const LOCKS: &str = "\
8: POSIX  ADVISORY  WRITE 3326619 00:81:196048790 120 120
9: POSIX  ADVISORY  READ 3326619 00:81:196048790 124 124
10: POSIX  ADVISORY  READ 3326621 00:81:196048787 1073741826 1073742335
11: -> POSIX  ADVISORY  WRITE 3326621 00:81:196048790 120 120
20: POSIX  ADVISORY  WRITE 2378068 00:3e:177936041 0 EOF
";

    #[test]
    fn only_a_held_write_lock_on_the_database_files_counts() {
        let database: BTreeSet<u64> = [196048787, 196048789, 196048790].into();
        assert!(listed_write_lock(LOCKS, 3326619, &database));
        assert!(!listed_write_lock(LOCKS, 3326621, &database));
        assert!(!listed_write_lock(LOCKS, 2378068, &database));
        assert!(!listed_write_lock(LOCKS, 3326619, &[177936041].into()));
    }
}
