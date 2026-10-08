//! 共享 SQLite 的锁是进程持有的 POSIX 记录锁，冻结持写锁的节点会让其余节点的 Task 写入一直等到 SIGCONT。
//! 测试要模拟的是节点卡死，不是 SQLite 写者卡死，所以 Linux 上 SIGSTOP 之后读 `/proc/locks`，持写锁就放行片刻再冻结。

use std::collections::BTreeSet;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const ATTEMPTS: u32 = 200;
const RELEASE: Duration = Duration::from_millis(20);
const STOP_LIMIT: Duration = Duration::from_secs(5);

/// 冻结 `pid`，直到它不持有 `database` 及其 `-wal`、`-shm` 上的写锁；没有 `/proc/locks` 的系统直接冻结。
/// Linux 上一个库文件都查不到时无从判断写锁，返回错误而不冻结。
pub(super) fn stop_outside_write_lock(pid: libc::pid_t, database: Option<&Path>) -> io::Result<()> {
    let watched = database
        .filter(|_| cfg!(target_os = "linux"))
        .map(watched_inodes)
        .transpose()?;
    for _ in 0..ATTEMPTS {
        send(pid, libc::SIGSTOP)?;
        let Some(inodes) = &watched else {
            return Ok(());
        };
        wait_stopped(pid)?;
        let locks = std::fs::read_to_string("/proc/locks")?;
        if !holds_write_lock(&locks, pid, inodes) {
            return Ok(());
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

/// `sqlite://` 或 `sqlite:` URL 指向的数据库文件；相对路径按节点工作目录解析，其他存储返回 `None`。
pub(super) fn sqlite_file(url: &str, working_directory: &Path) -> Option<PathBuf> {
    let path = url
        .strip_prefix("sqlite://")
        .or_else(|| url.strip_prefix("sqlite:"))?;
    let path = path.split('?').next().unwrap_or(path);
    if path.is_empty() || path == ":memory:" {
        return None;
    }
    Some(working_directory.join(path))
}

fn watched_inodes(database: &Path) -> io::Result<BTreeSet<u64>> {
    let inodes: BTreeSet<u64> = ["", "-wal", "-shm"]
        .iter()
        .filter_map(|suffix| {
            let mut path = database.as_os_str().to_owned();
            path.push(suffix);
            std::fs::metadata(path).ok().map(|metadata| metadata.ino())
        })
        .collect();
    if inodes.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "cannot inspect write locks: {} and its -wal, -shm files do not exist",
                database.display()
            ),
        ));
    }
    Ok(inodes)
}

/// `/proc/locks` 每行形如 `8: POSIX  ADVISORY  WRITE 3326619 00:81:196048790 120 120`；`->` 行是排队等锁的请求，不算持有。
fn holds_write_lock(locks: &str, pid: libc::pid_t, inodes: &BTreeSet<u64>) -> bool {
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
fn wait_stopped(pid: libc::pid_t) -> io::Result<()> {
    let deadline = Instant::now() + STOP_LIMIT;
    loop {
        if process_state(pid)? == "T" {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("pid {pid} did not stop within {STOP_LIMIT:?} of SIGSTOP"),
            ));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// `/proc/<pid>/stat` 第二列是括号包住、可能含空格的命令名，状态是右括号之后的第一列。
fn process_state(pid: libc::pid_t) -> io::Result<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))?;
    Ok(stat
        .rsplit(')')
        .next()
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap_or_default()
        .to_owned())
}

#[allow(unsafe_code)]
pub(super) fn send(pid: libc::pid_t, signal: libc::c_int) -> io::Result<()> {
    // SAFETY: kill(2) 只读取参数，pid 来自调用方持有、尚未 wait 的子进程。
    if unsafe { libc::kill(pid, signal) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::{holds_write_lock, sqlite_file};
    use std::collections::BTreeSet;
    use std::path::Path;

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

    #[test]
    fn only_sqlite_files_are_watched() {
        let node = Path::new("/run/node-1");
        assert_eq!(
            sqlite_file("sqlite:///tmp/c/tasks.sqlite?mode=rwc", node).as_deref(),
            Some(Path::new("/tmp/c/tasks.sqlite"))
        );
        assert_eq!(
            sqlite_file("sqlite://tasks.sqlite", node).as_deref(),
            Some(Path::new("/run/node-1/tasks.sqlite"))
        );
        assert_eq!(
            sqlite_file("sqlite:/tmp/c/tasks.sqlite", node).as_deref(),
            Some(Path::new("/tmp/c/tasks.sqlite"))
        );
        assert_eq!(
            sqlite_file("sqlite:tasks.sqlite?mode=rwc", node).as_deref(),
            Some(Path::new("/run/node-1/tasks.sqlite"))
        );
        assert_eq!(sqlite_file("sqlite://:memory:", node), None);
        assert_eq!(sqlite_file("sqlite::memory:", node), None);
        assert_eq!(sqlite_file("postgres://db/tasks", node), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_node_without_the_write_lock_is_frozen_on_the_first_stop() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pid = libc::pid_t::try_from(child.id()).unwrap();
        let database = tempfile::NamedTempFile::new().unwrap();
        super::stop_outside_write_lock(pid, Some(database.path())).unwrap();
        assert_eq!(super::process_state(pid).unwrap(), "T");
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_missing_database_file_fails_without_freezing() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pid = libc::pid_t::try_from(child.id()).unwrap();
        let root = tempfile::tempdir().unwrap();
        let error = super::stop_outside_write_lock(pid, Some(&root.path().join("tasks.sqlite")))
            .expect_err("an uninspectable database must not be frozen blindly");
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert_ne!(super::process_state(pid).unwrap(), "T");
        child.kill().unwrap();
        child.wait().unwrap();
    }
}
