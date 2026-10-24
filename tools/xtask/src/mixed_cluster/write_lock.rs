//! 外部 `sqlite3` 进程在共享库上持写锁：持锁后进程里第一批写入已开始等写锁，admission 期限到期时返回 504 `task_commit_unknown`、
//! 释放后照常提交；之后入队的写入到期时仍在排队，返回 503。领取每 50ms 轮询一次，第一批常常只有领取，所以持锁前后另开几条
//! 不停发射的线程，让第一批里有发射的接纳，C6 的「按原键重发恰好一行」与「503 没有行」两条判据因此都有运行证据。

use super::audit::Emissions;
use anyhow::{bail, ensure, Context, Result};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// 长于 full-backend 的 admission 期限（2s），短于 SQLite 的 busy 期限（sqlx 缺省 5s）。
const HOLD: Duration = Duration::from_secs(4);
const PULSES: usize = 5;
const BETWEEN: Duration = Duration::from_secs(1);
/// 持锁期间到期的 Cron occurrence 在释放后补发，等补发落定再进检查点的 6s 计数窗口。
const CRON_CATCH_UP: Duration = Duration::from_secs(6);

/// 持锁直到 Event 发射既出现过 503 又出现过确认未知，返回两种结局的条数。
pub fn provoke(
    database: &Path,
    emissions: &Emissions,
    burst: &AtomicBool,
) -> Result<(usize, usize)> {
    for _ in 0..PULSES {
        burst.store(true, Ordering::SeqCst);
        let held = WriteLock::acquire(database).inspect(|_| std::thread::sleep(HOLD));
        burst.store(false, Ordering::SeqCst);
        held?.release()?;
        let (rejected, unconfirmed) = emissions.outcomes();
        if rejected > 0 && unconfirmed > 0 {
            std::thread::sleep(CRON_CATCH_UP);
            return Ok((rejected, unconfirmed));
        }
        std::thread::sleep(BETWEEN);
    }
    let (rejected, unconfirmed) = emissions.outcomes();
    bail!(
        "{PULSES} write locks of {HOLD:?} produced {rejected} rejected and {unconfirmed} unconfirmed audit emits; both are needed"
    )
}

struct WriteLock {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl WriteLock {
    /// 返回时 `sqlite3` 已在库上开了 IMMEDIATE 事务；`-bail` 让拿不到锁时直接退出，不再打印确认行。
    fn acquire(database: &Path) -> Result<Self> {
        let mut child = Command::new("sqlite3")
            .args(["-batch", "-bail"])
            .arg(database)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("mixed-cluster needs the sqlite3 command-line shell on PATH")?;
        let stdout = child.stdout.take().expect("piped stdout");
        let mut lock = Self {
            stdin: child.stdin.take(),
            child,
        };
        let stdin = lock.stdin.as_mut().expect("piped stdin");
        stdin.write_all(b".timeout 10000\nBEGIN IMMEDIATE;\nSELECT 'locked';\n")?;
        stdin.flush()?;
        let mut line = String::new();
        BufReader::new(stdout).read_line(&mut line)?;
        ensure!(
            line.trim() == "locked",
            "sqlite3 did not take the write lock on {}",
            database.display()
        );
        Ok(lock)
    }

    fn release(mut self) -> Result<()> {
        let mut stdin = self.stdin.take().expect("lock is held");
        stdin.write_all(b"ROLLBACK;\n")?;
        drop(stdin);
        let status = self.child.wait()?;
        ensure!(status.success(), "sqlite3 exited with {status}");
        Ok(())
    }
}

impl Drop for WriteLock {
    fn drop(&mut self) {
        if self.stdin.is_some() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
