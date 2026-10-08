//! 共用一个 SQLite 文件的进程不能在持有写锁时被冻结：SQLite 的锁是进程持有的 POSIX 记录锁，
//! 冻结的持锁进程不释放它，其余进程的写入一直等到 SIGCONT。场景要冻结的是 kxed 进程，不是 SQLite 的写者，
//! 所以 SIGSTOP 之后读 `/proc/locks`，持写锁就 SIGCONT 片刻再冻结。

use anyhow::{bail, Context, Result};
use std::collections::BTreeSet;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::{Duration, Instant};

const ATTEMPTS: u32 = 200;

/// 冻结 `pid`，直到它不持有 `database` 及其 `-wal`、`-shm` 上的写锁。只有 Linux 有 `/proc/locks`，其他系统直接冻结。
pub fn stop_outside_write_lock(pid: u32, database: &Path) -> Result<()> {
    let inodes = if cfg!(target_os = "linux") {
        watched_inodes(database)?
    } else {
        BTreeSet::new()
    };
    for retried in 0..ATTEMPTS {
        send(pid, libc::SIGSTOP, "SIGSTOP")?;
        if !cfg!(target_os = "linux") {
            return Ok(());
        }
        wait_stopped(pid)?;
        let locks = std::fs::read_to_string("/proc/locks").context("could not read /proc/locks")?;
        if !holds_write_lock(&locks, pid, &inodes) {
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

/// 一个库文件都查不到时无从判断写锁，报错而不是盲目冻结。
fn watched_inodes(database: &Path) -> Result<BTreeSet<u64>> {
    let inodes: BTreeSet<u64> = ["", "-wal", "-shm"]
        .iter()
        .filter_map(|suffix| {
            let mut path = database.as_os_str().to_owned();
            path.push(suffix);
            std::fs::metadata(path).ok().map(|metadata| metadata.ino())
        })
        .collect();
    if inodes.is_empty() {
        bail!(
            "cannot inspect write locks: {} and its -wal, -shm files do not exist",
            database.display()
        );
    }
    Ok(inodes)
}

/// `/proc/locks` 每行形如 `8: POSIX  ADVISORY  WRITE 3326619 00:81:196048790 120 120`；`->` 行是排队等锁的请求，不算持有。
fn holds_write_lock(locks: &str, pid: u32, inodes: &BTreeSet<u64>) -> bool {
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

/// kill 返回时信号可能还没生效，进程进入 `T` 状态之后读到的锁才不会再变。
fn wait_stopped(pid: u32) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .with_context(|| format!("could not read the state of pid {pid}"))?;
        if stat
            .rsplit(')')
            .next()
            .and_then(|rest| rest.split_whitespace().next())
            == Some("T")
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!("pid {pid} did not stop within 5s of SIGSTOP");
        }
        std::thread::sleep(Duration::from_millis(1));
    }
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
    use super::holds_write_lock;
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
        assert!(holds_write_lock(LOCKS, 3326619, &database));
        assert!(!holds_write_lock(LOCKS, 3326621, &database));
        assert!(!holds_write_lock(LOCKS, 2378068, &database));
        assert!(!holds_write_lock(LOCKS, 3326619, &[177936041].into()));
    }
}
