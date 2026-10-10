use super::freeze::{listed_write_lock, sqlite_file};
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
    assert!(listed_write_lock(LOCKS, 3326619, &database));
    assert!(!listed_write_lock(LOCKS, 3326621, &database));
    assert!(!listed_write_lock(LOCKS, 2378068, &database));
    assert!(!listed_write_lock(LOCKS, 3326619, &[177936041].into()));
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

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod process {
    use super::super::freeze::{stop_outside_write_lock, stopped};
    use crate::testing::EVENT_LIMIT;
    use std::io::ErrorKind;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command};
    use std::time::Instant;

    const HOLDER: &str = "KXED_FREEZE_LOCK_HOLDER";
    const HOLDER_TEST: &str = "testing::freeze_tests::process::write_lock_holder_entry";

    /// 用例结束或 panic 时都收掉子进程，SIGSTOP 中的子进程也能被 SIGKILL 结束。
    struct Reaped(Child);

    impl Drop for Reaped {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    impl Reaped {
        fn pid(&self) -> libc::pid_t {
            libc::pid_t::try_from(self.0.id()).unwrap()
        }
    }

    fn marker(database: &Path) -> PathBuf {
        database.with_extension("locked")
    }

    /// 被下面的用例以 `HOLDER` 重新执行时才生效：对库文件持有 SQLite WAL 写锁所在字节的 POSIX 写锁，直到被杀。
    #[test]
    #[allow(unsafe_code)]
    fn write_lock_holder_entry() {
        use std::os::fd::AsRawFd;
        let Some(database) = std::env::var_os(HOLDER) else {
            return;
        };
        let database = PathBuf::from(database);
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&database)
            .unwrap();
        let lock = libc::flock {
            l_start: 120,
            l_len: 1,
            l_pid: 0,
            l_type: libc::F_WRLCK as _,
            l_whence: libc::SEEK_SET as _,
        };
        // SAFETY: fd 由 `file` 持有到进程结束，F_SETLK 只读取栈上的 `lock`。
        assert_eq!(
            unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &lock) },
            0
        );
        std::fs::write(marker(&database), b"").unwrap();
        std::thread::sleep(EVENT_LIMIT);
        drop(file);
    }

    fn sleeper() -> Reaped {
        Reaped(Command::new("sleep").arg("30").spawn().unwrap())
    }

    #[test]
    fn a_node_without_the_write_lock_is_frozen_on_the_first_stop() {
        let child = sleeper();
        let database = tempfile::NamedTempFile::new().unwrap();
        stop_outside_write_lock(child.pid(), Some(database.path())).unwrap();
        assert!(stopped(child.pid()).unwrap());
    }

    #[test]
    fn a_missing_database_file_fails_without_freezing() {
        let child = sleeper();
        let root = tempfile::tempdir().unwrap();
        let error = stop_outside_write_lock(child.pid(), Some(&root.path().join("tasks.sqlite")))
            .expect_err("an uninspectable database must not be frozen blindly");
        assert_eq!(error.kind(), ErrorKind::NotFound);
        assert!(!stopped(child.pid()).unwrap());
    }

    #[test]
    fn a_node_holding_the_write_lock_is_never_left_frozen() {
        let root = tempfile::tempdir().unwrap();
        let database = root.path().join("tasks.sqlite");
        std::fs::write(&database, b"").unwrap();
        let holder = Reaped(
            Command::new(std::env::current_exe().unwrap())
                .args([HOLDER_TEST, "--exact", "--test-threads=1"])
                .env(HOLDER, &database)
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + EVENT_LIMIT;
        while !marker(&database).exists() {
            assert!(
                Instant::now() < deadline,
                "the holder never took the write lock"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let error = stop_outside_write_lock(holder.pid(), Some(&database))
            .expect_err("a process holding the write lock must not stay frozen");
        assert_eq!(error.kind(), ErrorKind::TimedOut);
        assert!(!stopped(holder.pid()).unwrap());
    }
}
