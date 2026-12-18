use super::super::{holds_write_lock, send, wait_stopped, watch, STOP_LIMIT};
use std::fs::File;
use std::os::fd::AsRawFd;
use std::process::{self, Child, Command, Stdio};
use std::sync::mpsc;

struct Writer(Child);

impl Drop for Writer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[allow(unsafe_code)]
fn set_byte(file: &impl AsRawFd, byte: libc::off_t, kind: libc::c_int) {
    let lock = libc::flock {
        l_type: kind as _,
        l_whence: libc::SEEK_SET as _,
        l_start: byte,
        l_len: 1,
        l_pid: 0,
    };
    // SAFETY: 调用期间文件和锁描述符均有效，F_SETLK 只读取给定范围且不等待其他持锁者。
    let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &lock) };
    assert_eq!(rc, 0, "{}", std::io::Error::last_os_error());
}

#[test]
fn a_stopped_writer_remains_visible_while_other_record_locks_change() {
    const CHILD: &str = "KXED_TEST_FREEZE_WRITER";
    if std::env::var(CHILD).as_deref() == Ok("1") {
        const SQLITE_RESERVED_BYTE: libc::off_t = 0x4000_0001;
        set_byte(&std::io::stdin(), SQLITE_RESERVED_BYTE, libc::F_WRLCK);
        send(process::id().try_into().unwrap(), libc::SIGSTOP).unwrap();
        return;
    }

    let path = std::env::temp_dir().join(format!("kxed-freeze-{}.sqlite", process::id()));
    let file = File::create_new(&path).unwrap();
    let watched = watch(&path);
    std::fs::remove_file(path).unwrap();
    let watched = watched.unwrap();
    let module = module_path!().split_once("::").unwrap().1;
    let test =
        format!("{module}::a_stopped_writer_remains_visible_while_other_record_locks_change");
    let writer = Writer(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &test])
            .env(CHILD, "1")
            .stdin(file.try_clone().unwrap())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let pid = writer.0.id().try_into().unwrap();
    wait_stopped(pid).unwrap();
    assert!(holds_write_lock(pid, &watched).unwrap());
    for count in [128, 512, 1024] {
        std::thread::scope(|scope| {
            let (ready, started) = mpsc::channel();
            let (finish, done) = mpsc::channel::<()>();
            let file = &file;
            scope.spawn(move || {
                for index in 0..count {
                    set_byte(file, 2 * index, libc::F_WRLCK);
                }
                ready.send(()).unwrap();
                while matches!(done.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                    for kind in [libc::F_WRLCK, libc::F_UNLCK] {
                        for index in count..2 * count {
                            set_byte(file, 2 * index, kind);
                        }
                    }
                }
            });
            started.recv_timeout(STOP_LIMIT).unwrap();
            for round in 0..128 {
                assert!(
                    holds_write_lock(pid, &watched).unwrap(),
                    "{count} locks, round {round}"
                );
            }
            drop(finish);
        });
    }
    drop(writer);
    assert!(!holds_write_lock(pid, &watched).unwrap());
}
