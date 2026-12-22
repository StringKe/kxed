//! TiDB Serverless 迁移表租约锁：以 `kxed_migration_locks` 替代空实现 `GET_LOCK`，
//! 支持并发建表 8028/1050 重试、原子抢锁与过期回收、后台保活续租与按 `owner` 安全释放。

use super::lock::{is_retryable_create_table_error, is_retryable_lock_op_error};
use crate::seaorm::connection::cause::ErrorCause;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, DbErr, Statement};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::watch;

const DEFAULT_LEASE_DURATION: Duration = Duration::from_secs(30);
const DEFAULT_RENEW_INTERVAL: Duration = Duration::from_secs(10);
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(100);
const MIN_RENEW_INTERVAL: Duration = Duration::from_millis(10);
const CREATE_TABLE_RETRY_BASE: Duration = Duration::from_millis(50);
const CREATE_TABLE_RETRY_CAP: Duration = Duration::from_millis(500);
const CREATE_TABLE_MAX_ATTEMPTS: u32 = 8;
const RELEASE_MAX_ATTEMPTS: u32 = 3;
const MAX_WAIT_FALLBACK: Duration = Duration::from_secs(86_400 * 365);

const CREATE_LOCK_TABLE_SQL: &str = "CREATE TABLE IF NOT EXISTS kxed_migration_locks (\
    lock_name VARCHAR(64) PRIMARY KEY, \
    owner VARCHAR(128) NOT NULL, \
    lease_until_ms BIGINT NOT NULL\
)";
const MYSQL_INSERT_SQL: &str = "INSERT IGNORE INTO kxed_migration_locks \
    (lock_name, owner, lease_until_ms) VALUES (?, ?, ?)";
const SQLITE_INSERT_SQL: &str = "INSERT OR IGNORE INTO kxed_migration_locks \
    (lock_name, owner, lease_until_ms) VALUES (?, ?, ?)";
const RECLAIM_EXPIRED_SQL: &str = "UPDATE kxed_migration_locks \
    SET owner = ?, lease_until_ms = ? WHERE lock_name = ? AND lease_until_ms <= ?";
const RENEW_LEASE_SQL: &str = "UPDATE kxed_migration_locks \
    SET lease_until_ms = ? WHERE lock_name = ? AND owner = ?";
const RELEASE_LEASE_SQL: &str = "DELETE FROM kxed_migration_locks \
    WHERE lock_name = ? AND owner = ?";

#[derive(Clone, Copy, Debug)]
pub(crate) struct TableLeaseConfig {
    pub(crate) lease_duration: Duration,
    pub(crate) renew_interval: Duration,
    pub(crate) poll_interval: Duration,
}

impl Default for TableLeaseConfig {
    fn default() -> Self {
        Self {
            lease_duration: DEFAULT_LEASE_DURATION,
            renew_interval: DEFAULT_RENEW_INTERVAL,
            poll_interval: DEFAULT_POLL_INTERVAL,
        }
    }
}

/// 已持有的表租约锁；释放前由后台任务按周期续租，丢弃时立即停止续租避免泄漏。
pub(crate) struct TableLease {
    db: DatabaseConnection,
    lock_name: String,
    owner: String,
    stop_tx: watch::Sender<bool>,
    renew_task: Option<tokio::task::JoinHandle<()>>,
}

impl TableLease {
    #[cfg(test)]
    pub(crate) fn owner(&self) -> &str {
        &self.owner
    }

    /// 先停止并等待后台续租退出，再按 `(lock_name, owner)` 安全删除锁行。
    pub(crate) async fn release(mut self) -> Result<(), DbErr> {
        let _ = self.stop_tx.send(true);
        if let Some(handle) = self.renew_task.take() {
            let _ = handle.await;
        }
        release_table_lease(&self.db, &self.lock_name, &self.owner)
            .await
            .map(drop)
    }
}

impl Drop for TableLease {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(true);
        if let Some(handle) = self.renew_task.take() {
            handle.abort();
        }
    }
}

/// 按默认租约参数抢占 `kxed_migration_locks` 行级租约锁并启动后台续租。
pub(crate) async fn acquire_table_lease(
    db: &DatabaseConnection,
    lock_name: &str,
    wait: Duration,
) -> Result<TableLease, DbErr> {
    acquire_table_lease_with_config(db, lock_name, wait, TableLeaseConfig::default()).await
}

pub(crate) async fn acquire_table_lease_with_config(
    db: &DatabaseConnection,
    lock_name: &str,
    wait: Duration,
    config: TableLeaseConfig,
) -> Result<TableLease, DbErr> {
    let deadline = Instant::now()
        .checked_add(wait)
        .unwrap_or_else(|| Instant::now() + MAX_WAIT_FALLBACK);
    ensure_lock_table(db, deadline).await?;
    let owner = generate_owner();
    loop {
        match try_acquire_once(db, lock_name, &owner, config.lease_duration).await {
            Ok(true) => break,
            Ok(false) => {}
            Err(error) if is_retryable_lock_op_error(&error) && Instant::now() < deadline => {
                crate::seaorm::connection::cause::debug(
                    "transient error while acquiring migration table lease; retrying",
                    &error,
                );
            }
            Err(error) => return Err(error),
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(DbErr::Custom(format_lock_timeout(lock_name, wait)));
        }
        let pause = config
            .poll_interval
            .min(deadline.saturating_duration_since(now));
        tokio::time::sleep(pause).await;
    }

    let (stop_tx, stop_rx) = watch::channel(false);
    let renew_task = spawn_renew_task(db.clone(), lock_name, &owner, config, stop_rx);

    Ok(TableLease {
        db: db.clone(),
        lock_name: lock_name.to_owned(),
        owner,
        stop_tx,
        renew_task: Some(renew_task),
    })
}

fn spawn_renew_task(
    db: DatabaseConnection,
    lock_name: &str,
    owner: &str,
    config: TableLeaseConfig,
    mut stop_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    let renew_lock = lock_name.to_owned();
    let renew_owner = owner.to_owned();
    let lease_duration = config.lease_duration;
    let renew_interval = config.renew_interval.max(MIN_RENEW_INTERVAL);
    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                _ = stop_rx.changed() => break,
                _ = tokio::time::sleep(renew_interval) => {}
            }
            if *stop_rx.borrow() {
                break;
            }
            match renew_table_lease(&db, &renew_lock, &renew_owner, lease_duration).await {
                Ok(true) => {}
                Ok(false) => {
                    tracing::warn!(
                        lock_name = renew_lock.as_str(),
                        owner = renew_owner.as_str(),
                        "migration table lease was lost before renewal"
                    );
                    break;
                }
                Err(error) => crate::seaorm::connection::cause::warn(
                    "migration table lease renewal failed",
                    &error,
                ),
            }
        }
    })
}

/// 幂等建表，遇到 TiDB 并发 DDL 引起的 8028（schema changed）或 1050（已存在）时退避重试。
pub(crate) async fn ensure_lock_table(
    db: &DatabaseConnection,
    deadline: Instant,
) -> Result<(), DbErr> {
    let mut backoff = CREATE_TABLE_RETRY_BASE;
    for attempt in 1..=CREATE_TABLE_MAX_ATTEMPTS {
        match db.execute_unprepared(CREATE_LOCK_TABLE_SQL).await {
            Ok(_) => return Ok(()),
            Err(error)
                if attempt < CREATE_TABLE_MAX_ATTEMPTS
                    && (is_retryable_create_table_error(&error)
                        || ErrorCause::of(&error).transient)
                    && Instant::now() < deadline =>
            {
                crate::seaorm::connection::cause::debug(
                    "retrying migration lock table creation after concurrent DDL error",
                    &error,
                );
                let pause = backoff.min(deadline.saturating_duration_since(Instant::now()));
                tokio::time::sleep(pause).await;
                backoff = backoff.saturating_mul(2).min(CREATE_TABLE_RETRY_CAP);
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// 原子抢锁：先 `INSERT [OR] IGNORE` 抢占空槽，未命中时再以 `lease_until_ms <= now` 条件更新回收过期租约。
pub(crate) async fn try_acquire_once(
    db: &DatabaseConnection,
    lock_name: &str,
    owner: &str,
    lease_duration: Duration,
) -> Result<bool, DbErr> {
    let backend = db.get_database_backend();
    let now_ms = current_time_ms();
    let lease_until_ms = now_ms.saturating_add(duration_ms(lease_duration));
    let insert_sql = match backend {
        DbBackend::Sqlite => SQLITE_INSERT_SQL,
        _ => MYSQL_INSERT_SQL,
    };
    let insert = Statement::from_sql_and_values(
        backend,
        insert_sql,
        [lock_name.into(), owner.into(), lease_until_ms.into()],
    );
    if db.execute_raw(insert).await?.rows_affected() > 0 {
        return Ok(true);
    }
    let reclaim = Statement::from_sql_and_values(
        backend,
        RECLAIM_EXPIRED_SQL,
        [
            owner.into(),
            lease_until_ms.into(),
            lock_name.into(),
            now_ms.into(),
        ],
    );
    Ok(db.execute_raw(reclaim).await?.rows_affected() > 0)
}

/// 仅当 `owner` 仍与锁表一致时延长租约，返回是否成功续租。
pub(crate) async fn renew_table_lease(
    db: &DatabaseConnection,
    lock_name: &str,
    owner: &str,
    lease_duration: Duration,
) -> Result<bool, DbErr> {
    let lease_until_ms = current_time_ms().saturating_add(duration_ms(lease_duration));
    let renew = Statement::from_sql_and_values(
        db.get_database_backend(),
        RENEW_LEASE_SQL,
        [lease_until_ms.into(), lock_name.into(), owner.into()],
    );
    Ok(db.execute_raw(renew).await?.rows_affected() > 0)
}

/// 按 `(lock_name, owner)` 条件删除锁行，避免租约过期后误删其他节点已接管的锁；遇瞬时错误重试。
pub(crate) async fn release_table_lease(
    db: &DatabaseConnection,
    lock_name: &str,
    owner: &str,
) -> Result<bool, DbErr> {
    let mut backoff = CREATE_TABLE_RETRY_BASE;
    for attempt in 1..=RELEASE_MAX_ATTEMPTS {
        let release = Statement::from_sql_and_values(
            db.get_database_backend(),
            RELEASE_LEASE_SQL,
            [lock_name.into(), owner.into()],
        );
        match db.execute_raw(release).await {
            Ok(result) => return Ok(result.rows_affected() > 0),
            Err(error) if attempt < RELEASE_MAX_ATTEMPTS && is_retryable_lock_op_error(&error) => {
                crate::seaorm::connection::cause::debug(
                    "transient error while releasing migration table lease; retrying",
                    &error,
                );
                tokio::time::sleep(backoff).await;
                backoff = backoff.saturating_mul(2).min(CREATE_TABLE_RETRY_CAP);
            }
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

pub(crate) fn current_time_ms() -> i64 {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
}

fn duration_ms(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis().max(1)).unwrap_or(i64::MAX)
}

fn generate_owner() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let rand_hi = RandomState::new().build_hasher().finish();
    let rand_lo = RandomState::new().build_hasher().finish();
    format!(
        "kxed-{}-{}-{seq}-{rand_hi:016x}{rand_lo:016x}",
        std::process::id(),
        current_time_ms()
    )
}

fn format_lock_timeout(lock_name: &str, wait: Duration) -> String {
    if wait >= Duration::from_secs(1) {
        format!(
            "migration lock {lock_name} was not acquired within {}s",
            wait.as_secs()
        )
    } else {
        format!(
            "migration lock {lock_name} was not acquired within {}ms",
            wait.as_millis()
        )
    }
}
