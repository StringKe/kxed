use anyhow::{bail, Context, Result};
use std::path::Path;

/// 冻结 `pid`，直到它不持有 `database` 及其 `-wal`、`-shm` 上的写锁；判定见 `kxed_utils::freeze`。
pub fn stop_outside_write_lock(pid: u32, database: &Path) -> Result<()> {
    let Ok(target) = libc::pid_t::try_from(pid) else {
        bail!("pid {pid} is out of range");
    };
    let retried = kxed_utils::freeze::stop_outside_write_lock(target, Some(database))
        .with_context(|| format!("could not freeze pid {pid}"))?;
    if retried > 0 {
        println!(
            "sigstop pid={pid} retried {retried} times until it held no write lock on {}",
            database.display()
        );
    }
    Ok(())
}
