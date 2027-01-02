//! `DbErr` 标准语义分类与带抖动指数退避的事务冲突重试。

use std::collections::hash_map::RandomState;
use std::future::Future;
use std::hash::BuildHasher;
use std::sync::Arc;
use std::time::Duration;

use kxed_utils::retry::{BackoffPolicy, JitterMode};
use sea_orm::sqlx::error::{DatabaseError, ErrorKind};
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr, RuntimeErr, SqlErr, SqlxError};

const DEFAULT_MAX_ATTEMPTS: u32 = 5;
const DEFAULT_INITIAL_BACKOFF: Duration = Duration::from_millis(10);
const DEFAULT_MAX_BACKOFF: Duration = Duration::from_millis(200);

/// 事务冲突退避重试配置。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TxRetryConfig {
    /// 最大尝试次数（含首次；`0` 按 `1` 次计）。
    pub max_attempts: u32,
    /// 首次重试的基础退避时长。
    pub initial_backoff: Duration,
    /// 指数退避上限。
    pub max_backoff: Duration,
}

impl TxRetryConfig {
    /// 按指定最大尝试次数构造重试配置，其余参数沿用默认值。
    #[must_use]
    pub const fn new(max_attempts: u32) -> Self {
        Self {
            max_attempts,
            initial_backoff: DEFAULT_INITIAL_BACKOFF,
            max_backoff: DEFAULT_MAX_BACKOFF,
        }
    }

    /// 设置首次重试的基础退避时长。
    #[must_use]
    pub const fn with_initial_backoff(mut self, initial_backoff: Duration) -> Self {
        self.initial_backoff = initial_backoff;
        self
    }

    /// 设置指数退避上限。
    #[must_use]
    pub const fn with_max_backoff(mut self, max_backoff: Duration) -> Self {
        self.max_backoff = max_backoff;
        self
    }
}

impl Default for TxRetryConfig {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_ATTEMPTS)
    }
}

/// 判定 `DbErr` 是否属于唯一约束冲突（MySQL/TiDB `1062`、PostgreSQL `23505`、SQLite `UNIQUE`/`PRIMARY KEY` `2067`/`1555`）。
pub fn is_unique_violation(error: &DbErr) -> bool {
    if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) {
        return true;
    }
    if let Some(db) = database_error(error) {
        if db.kind() == ErrorKind::UniqueViolation {
            return true;
        }
        let code = db.code();
        if matches!(code.as_deref(), Some("23505" | "1555" | "2067")) {
            return true;
        }
        if mysql_number(db, code.as_deref()) == Some(1062) {
            return true;
        }
    }
    let lower = error.to_string().to_ascii_lowercase();
    lower.contains("unique constraint failed")
        || lower.contains("duplicate entry")
        || lower.contains("duplicate key value violates unique constraint")
        || lower.contains("(23505)")
        || has_mysql_error_number(&lower, 1062)
}

/// 判定 `DbErr` 是否属于可安全回滚重放的事务冲突（MySQL/TiDB 死锁 `1213`、锁等待超时 `1205`、TiDB 写冲突 `9007`/`8002`/`8022`/`8028`、PostgreSQL `40001`/`40P01`/`55P03` 与 SQLite `SQLITE_BUSY`/`SQLITE_LOCKED`）。
/// 唯一约束冲突永不归类为可重试事务冲突，防止冲突键值碰巧含错误号时误重试。
pub fn is_retryable_tx_conflict(error: &DbErr) -> bool {
    if is_unique_violation(error) {
        return false;
    }
    if let Some(db) = database_error(error) {
        let code = db.code();
        if let Some(sqlite) = code.as_deref().and_then(sqlite_code) {
            return matches!(sqlite, 5 | 261 | 517 | 773 | 6 | 262);
        }
        if matches!(code.as_deref(), Some("40001" | "40P01" | "55P03")) {
            return true;
        }
        if matches!(
            mysql_number(db, code.as_deref()),
            Some(1213 | 1205 | 9007 | 8002 | 8022 | 8028)
        ) {
            return true;
        }
    }
    let lower = error.to_string().to_ascii_lowercase();
    lower.contains("deadlock")
        || lower.contains("write conflict")
        || lower.contains("lock wait timeout")
        || lower.contains("database is locked")
        || lower.contains("database is busy")
        || lower.contains("database table is locked")
        || lower.contains("could not serialize access")
        || lower.contains("(40001)")
        || lower.contains("(40p01)")
        || lower.contains("(55p03)")
        || has_mysql_error_number(&lower, 1213)
        || has_mysql_error_number(&lower, 1205)
        || has_mysql_error_number(&lower, 9007)
        || has_mysql_error_number(&lower, 8002)
}

/// 使用默认 [`TxRetryConfig`] 在单个事务内执行 `work` 并提交；仅在开启、执行或提交遇到 [`is_retryable_tx_conflict`] 认定的事务冲突时回滚并按等幅抖动指数退避重放。
/// 非冲突错误（如唯一键冲突、业务错误）回滚后立刻返回；事务外副作用须置于本函数成功返回之后。
pub async fn with_tx_retry<T, F, Fut>(db: &DatabaseConnection, work: F) -> Result<T, DbErr>
where
    F: FnMut(Arc<DatabaseTransaction>) -> Fut,
    Fut: Future<Output = Result<T, DbErr>>,
{
    with_tx_retry_with_config(db, TxRetryConfig::default(), work).await
}

/// 按指定 [`TxRetryConfig`] 在单个事务内执行 `work` 并对可重试事务冲突执行带抖动指数退避重试。
pub async fn with_tx_retry_with_config<T, F, Fut>(
    db: &DatabaseConnection,
    config: TxRetryConfig,
    mut work: F,
) -> Result<T, DbErr>
where
    F: FnMut(Arc<DatabaseTransaction>) -> Fut,
    Fut: Future<Output = Result<T, DbErr>>,
{
    let max_attempts = config.max_attempts.max(1);
    let max_backoff = config.max_backoff.max(config.initial_backoff);
    let policy =
        BackoffPolicy::new(config.initial_backoff, max_backoff).with_jitter(JitterMode::Equal);
    let mut attempt = 1_u32;

    loop {
        match run_once(db, &mut work).await {
            Ok(value) => return Ok(value),
            Err(error) if attempt < max_attempts && is_retryable_tx_conflict(&error) => {
                let pause = jittered_delay(&policy, attempt);
                tracing::debug!(
                    attempt,
                    max_attempts,
                    delay_ms = pause.as_millis() as u64,
                    "retryable database transaction conflict; backing off before replay"
                );
                if !pause.is_zero() {
                    tokio::time::sleep(pause).await;
                }
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

async fn run_once<T, F, Fut>(db: &DatabaseConnection, work: &mut F) -> Result<T, DbErr>
where
    F: FnMut(Arc<DatabaseTransaction>) -> Fut,
    Fut: Future<Output = Result<T, DbErr>>,
{
    let txn = super::transaction::open_immediate(db).await?;
    let txn = Arc::new(txn);
    let result = Box::pin(work(Arc::clone(&txn))).await;
    let Ok(txn) = Arc::try_unwrap(txn) else {
        return Err(DbErr::Custom(
            "the transaction handle outlived the transaction closure".to_owned(),
        ));
    };
    match result {
        Ok(value) => {
            txn.commit().await?;
            Ok(value)
        }
        Err(error) => {
            if let Err(rollback) = txn.rollback().await {
                super::cause::debug("database transaction rollback failed", &rollback);
            }
            Err(error)
        }
    }
}

fn jittered_delay(policy: &BackoffPolicy, attempt: u32) -> Duration {
    let unit = (RandomState::new().hash_one(attempt) as f64) / (u64::MAX as f64);
    policy.delay_for_attempt(attempt.saturating_sub(1), unit)
}

fn database_error(error: &DbErr) -> Option<&dyn DatabaseError> {
    match error {
        DbErr::Exec(RuntimeErr::SqlxError(err)) | DbErr::Query(RuntimeErr::SqlxError(err)) => {
            match err.as_ref() {
                SqlxError::Database(db) => Some(db.as_ref()),
                _ => None,
            }
        }
        _ => None,
    }
}

fn sqlite_code(code: &str) -> Option<i32> {
    (code.len() < 5 && code.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| code.parse().ok())
        .flatten()
}

fn mysql_number(error: &dyn DatabaseError, code: Option<&str>) -> Option<u16> {
    let text = error.to_string();
    let end = text.find(|c: char| !c.is_ascii_digit())?;
    let expected = match code {
        Some(code) => format!(" ({code}): "),
        None => ": ".to_owned(),
    };
    (end > 0 && text[end..].starts_with(&expected))
        .then(|| text[..end].parse().ok())
        .flatten()
}

fn has_mysql_error_number(lower: &str, number: u16) -> bool {
    let prefix_paren = format!("{number} (");
    let prefix_colon = format!("{number}:");
    let spaced_paren = format!(" {number} (");
    let spaced_colon = format!(" {number}:");
    let error_space = format!("error {number} ");
    let error_colon = format!("error {number}:");
    lower.starts_with(&prefix_paren)
        || lower.starts_with(&prefix_colon)
        || lower.contains(&spaced_paren)
        || lower.contains(&spaced_colon)
        || lower.contains(&error_space)
        || lower.contains(&error_colon)
}
