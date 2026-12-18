#[cfg(target_os = "linux")]
mod sqlite;

use super::stat_stopped;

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
        let error = resume_on_error(pid, || Err(io::Error::from_raw_os_error(errno))).unwrap_err();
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
