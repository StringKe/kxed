//! 共享 SQLite 的锁是进程持有的 POSIX 记录锁，冻结持写锁的进程会让其余进程的写入一直等到 SIGCONT。
//! 所以 SIGSTOP 之后查写锁（Linux 读 `/proc/locks`，macOS 用 `F_GETLK`），持写锁就放行片刻再冻结。
//! facade 与 xtask 各有一份逐字节相同的 `freeze/stop.rs`，由 `cargo xtask code-shape` 校验。

#[cfg(any(target_os = "linux", test))]
use std::collections::BTreeSet;
use std::io;
#[cfg(target_os = "linux")]
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::time::Instant;

const ATTEMPTS: u32 = 200;
const RELEASE: Duration = Duration::from_millis(20);
#[cfg(any(target_os = "linux", target_os = "macos"))]
const STOP_LIMIT: Duration = Duration::from_secs(5);

/// 冻结 `pid`，直到它不持有 `database` 及其 `-wal`、`-shm` 上的写锁，返回因持锁放行的次数。
/// Linux 与 macOS 之外的系统直接冻结；一个库文件都查不到时无从判断写锁，返回错误而不冻结。
pub(crate) fn stop_outside_write_lock(
    pid: libc::pid_t,
    database: Option<&Path>,
) -> io::Result<u32> {
    let watched = database
        .filter(|_| cfg!(any(target_os = "linux", target_os = "macos")))
        .map(watch)
        .transpose()?;
    for retried in 0..ATTEMPTS {
        send(pid, libc::SIGSTOP)?;
        let Some(watched) = &watched else {
            return Ok(retried);
        };
        let held = resume_on_error(pid, || {
            wait_stopped(pid)?;
            holds_write_lock(pid, watched)
        })?;
        if !held {
            return Ok(retried);
        }
        send(pid, libc::SIGCONT)?;
        std::thread::sleep(RELEASE);
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        format!(
            "pid {pid} held a write lock on {} at each of {ATTEMPTS} stops",
            database.map_or_else(String::new, |path| path.display().to_string())
        ),
    ))
}

fn resume_on_error(
    pid: libc::pid_t,
    inspect: impl FnOnce() -> io::Result<bool>,
) -> io::Result<bool> {
    inspect().map_err(|error| match send(pid, libc::SIGCONT) {
        Ok(()) => error,
        Err(resume) => io::Error::new(
            resume.kind(),
            format!("{error}; cannot resume pid {pid}: {resume}"),
        ),
    })
}

#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct FileId {
    major: u64,
    minor: u64,
    inode: u64,
}

#[cfg(target_os = "linux")]
type Watched = BTreeSet<FileId>;
/// 关闭 fd 会释放本进程在该文件上的全部 POSIX 锁，所以调用方进程不能自己持有这个库的连接。
#[cfg(target_os = "macos")]
type Watched = Vec<std::fs::File>;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
type Watched = ();

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn watch(database: &Path) -> io::Result<Watched> {
    let watched: Watched = ["", "-wal", "-shm"]
        .iter()
        .filter_map(|suffix| {
            let mut path = database.as_os_str().to_owned();
            path.push(suffix);
            #[cfg(target_os = "linux")]
            return std::fs::metadata(path).ok().map(|metadata| FileId {
                major: libc::major(metadata.dev()).into(),
                minor: libc::minor(metadata.dev()).into(),
                inode: metadata.ino(),
            });
            #[cfg(target_os = "macos")]
            return std::fs::File::open(path).ok();
        })
        .collect();
    if watched.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "cannot inspect write locks: {} and its -wal, -shm files do not exist",
                database.display()
            ),
        ));
    }
    Ok(watched)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn watch(_: &Path) -> io::Result<Watched> {
    Ok(())
}

#[cfg(target_os = "linux")]
fn holds_write_lock(pid: libc::pid_t, inodes: &Watched) -> io::Result<bool> {
    Ok(listed_write_lock(
        &std::fs::read_to_string("/proc/locks")?,
        pid,
        inodes,
    ))
}

/// 以读锁探测只会撞上写锁。POSIX 不规定多个冲突锁里返回哪一个，命中其他进程的锁时继续探它两侧的区间。
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn holds_write_lock(pid: libc::pid_t, files: &Watched) -> io::Result<bool> {
    use std::os::fd::AsRawFd;
    for file in files {
        let mut ranges: Vec<(libc::off_t, libc::off_t)> = vec![(0, 0)];
        while let Some((start, len)) = ranges.pop() {
            let mut lock = libc::flock {
                l_start: start,
                l_len: len,
                l_pid: 0,
                l_type: libc::F_RDLCK,
                l_whence: libc::SEEK_SET as libc::c_short,
            };
            // SAFETY: fd 由 `file` 持有到调用结束，`lock` 是本栈帧上的 flock，F_GETLK 只写回这一个结构体。
            if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut lock) } == -1 {
                return Err(io::Error::last_os_error());
            }
            if lock.l_type == libc::F_UNLCK {
                continue;
            }
            if lock.l_pid == pid {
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

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn holds_write_lock(_: libc::pid_t, _: &Watched) -> io::Result<bool> {
    Ok(false)
}

/// `/proc/locks` 每行形如 `8: POSIX  ADVISORY  WRITE 3326619 00:81:196048790 120 120`；`->` 行是排队等锁的请求，不算持有。
#[cfg(any(target_os = "linux", test))]
fn listed_write_lock(locks: &str, pid: libc::pid_t, files: &BTreeSet<FileId>) -> bool {
    let pid = pid.to_string();
    locks.lines().any(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        fields.get(1) == Some(&"POSIX")
            && fields.get(3) == Some(&"WRITE")
            && fields.get(4) == Some(&pid.as_str())
            && fields
                .get(5)
                .and_then(|device| {
                    let mut fields = device.splitn(3, ':');
                    Some(FileId {
                        major: u64::from_str_radix(fields.next()?, 16).ok()?,
                        minor: u64::from_str_radix(fields.next()?, 16).ok()?,
                        inode: fields.next()?.parse().ok()?,
                    })
                })
                .is_some_and(|file| files.contains(&file))
    })
}

/// kill 返回时信号可能还没生效，进程进入停止状态之后读到的锁才不会再变。
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn wait_stopped(pid: libc::pid_t) -> io::Result<()> {
    let deadline = Instant::now() + STOP_LIMIT;
    while !stopped(pid)? {
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("pid {pid} did not stop within {STOP_LIMIT:?} of SIGSTOP"),
            ));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn wait_stopped(_: libc::pid_t) -> io::Result<()> {
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn stopped(pid: libc::pid_t) -> io::Result<bool> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))?;
    Ok(stat_stopped(&stat))
}

/// `/proc/<pid>/stat` 第二列是括号包住、可能含空格与括号的命令名，状态是最后一个右括号之后的第一列。
#[cfg(any(target_os = "linux", test))]
fn stat_stopped(stat: &str) -> bool {
    stat.rsplit_once(')')
        .and_then(|(_, rest)| rest.split_whitespace().next())
        == Some("T")
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub(crate) fn stopped(pid: libc::pid_t) -> io::Result<bool> {
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: proc_bsdinfo 只含整数与字节数组，全零是合法值；proc_pidinfo 最多写入 `size` 字节。
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let written =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    if written != size {
        return Err(io::Error::last_os_error());
    }
    Ok(info.pbi_status == libc::SSTOP)
}

#[allow(unsafe_code)]
pub(crate) fn send(pid: libc::pid_t, signal: libc::c_int) -> io::Result<()> {
    // SAFETY: kill(2) 只读取参数，pid 来自调用方持有、尚未 wait 的子进程。
    if unsafe { libc::kill(pid, signal) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::{listed_write_lock, stat_stopped, FileId};
    use std::collections::BTreeSet;

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn failed_inspection_resumes_the_child_and_preserves_the_error() {
        use super::{resume_on_error, stopped, wait_stopped, STOP_LIMIT};
        use std::io;
        use std::process::{Child, Command};
        use std::time::Instant;

        struct Reaped(Child);
        impl Drop for Reaped {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        for errno in [libc::EACCES, libc::ETIMEDOUT] {
            let mut child = Reaped(
                Command::new("sh")
                    .args(["-c", "kill -STOP $$; exit 0"])
                    .spawn()
                    .unwrap(),
            );
            let pid = libc::pid_t::try_from(child.0.id()).unwrap();
            wait_stopped(pid).unwrap();
            assert!(!resume_on_error(pid, || Ok(false)).unwrap());
            assert!(stopped(pid).unwrap());
            let error =
                resume_on_error(pid, || Err(io::Error::from_raw_os_error(errno))).unwrap_err();
            assert_eq!(error.raw_os_error(), Some(errno));
            let deadline = Instant::now() + STOP_LIMIT;
            loop {
                if let Some(status) = child.0.try_wait().unwrap() {
                    assert!(status.success());
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "child remained stopped after inspection failed"
                );
                std::thread::yield_now();
            }
        }
    }

    const LOCKS: &str = "\
8: POSIX  ADVISORY  WRITE 3326619 00:81:196048790 120 120
9: POSIX  ADVISORY  READ 3326619 00:81:196048790 124 124
10: POSIX  ADVISORY  READ 3326621 00:81:196048787 1073741826 1073742335
11: -> POSIX  ADVISORY  WRITE 3326621 00:81:196048790 120 120
20: POSIX  ADVISORY  WRITE 2378068 00:3e:177936041 0 EOF
";

    #[test]
    fn only_a_held_write_lock_on_the_same_device_and_inode_counts() {
        let database: BTreeSet<_> = [196048787, 196048789, 196048790]
            .map(|inode| FileId {
                major: 0,
                minor: 0x81,
                inode,
            })
            .into();
        assert!(listed_write_lock(LOCKS, 3326619, &database));
        assert!(!listed_write_lock(LOCKS, 3326621, &database));
        assert!(!listed_write_lock(LOCKS, 2378068, &database));
        for (from, to) in [
            ("00:81", "00:82"),
            ("00:81", "01:81"),
            ("196048790", "177936041"),
        ] {
            assert!(!listed_write_lock(
                &LOCKS.replace(from, to),
                3326619,
                &database
            ));
        }
    }

    #[test]
    fn the_state_is_read_after_the_last_parenthesis_of_the_command_name() {
        assert!(stat_stopped(
            "3326619 (kxed-smoke) T 1 3326619 3326619 0 -1"
        ));
        assert!(stat_stopped("3326619 (a) (b c) T 1 3326619"));
        assert!(!stat_stopped(
            "3326619 (kxed-smoke) S 1 3326619 3326619 0 -1"
        ));
        assert!(!stat_stopped("3326619 (a) T (b) S 1"));
        assert!(!stat_stopped("3326619 (kxed-sm"));
        assert!(!stat_stopped("3326619 (kxed-smoke)"));
        assert!(!stat_stopped(""));
    }
}
