//! 在 PostgreSQL 容器里持有 Task 记录表的排他锁：提交语句已在服务端排队时接纳期限到期，得到确定的 `task_commit_unknown`。

use super::{Container, Kind};
use anyhow::{bail, ensure, Context, Result};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const TABLE: &str = "kxed_task_records";
const ACQUIRED: Duration = Duration::from_secs(20);

/// 锁在 `hold` 到期时随事务提交释放；`release` 等它结束，丢弃时终止后台的 psql。
pub struct TaskLock {
    child: Child,
}

impl TaskLock {
    pub fn release(mut self) -> Result<()> {
        let status = self.child.wait()?;
        ensure!(status.success(), "the lock holder exited with {status}");
        Ok(())
    }
}

impl Drop for TaskLock {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Container {
    /// 返回时锁已持有。
    pub fn hold_task_lock(&self, hold: Duration) -> Result<TaskLock> {
        ensure!(
            self.kind == Kind::Postgres,
            "the task table lock is only built for PostgreSQL"
        );
        let sql = format!(
            "BEGIN; LOCK TABLE {TABLE} IN ACCESS EXCLUSIVE MODE; SELECT pg_sleep({}); COMMIT;",
            hold.as_secs()
        );
        let args = [
            "exec",
            self.name.as_str(),
            "psql",
            "-U",
            "postgres",
            "-d",
            "kxed",
            "-v",
            "ON_ERROR_STOP=1",
            "-q",
            "-c",
            sql.as_str(),
        ];
        println!(
            "+ docker exec {} psql (lock {TABLE} for {}s)",
            self.name,
            hold.as_secs()
        );
        let child = Command::new("docker")
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .context("could not run docker")?;
        let lock = TaskLock { child };
        let probe = format!(
            "SELECT count(*) FROM pg_locks WHERE locktype = 'relation' AND mode = 'AccessExclusiveLock' AND relation = '{TABLE}'::regclass"
        );
        let started = Instant::now();
        loop {
            let output = self.docker_quiet(&[
                "exec",
                self.name.as_str(),
                "psql",
                "-U",
                "postgres",
                "-d",
                "kxed",
                "-tA",
                "-c",
                probe.as_str(),
            ])?;
            if String::from_utf8_lossy(&output.stdout).trim() == "1" {
                return Ok(lock);
            }
            if started.elapsed() > ACQUIRED {
                bail!(
                    "the lock on {TABLE} was not acquired within {}ms",
                    ACQUIRED.as_millis()
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}
