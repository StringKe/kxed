mod cancel;
mod cancellable;
mod control;
mod drain;
mod failure;
mod mysql_session;
mod session;
mod terminate;
#[cfg(all(test, feature = "seaorm-mysql"))]
mod tests;
mod timed;
mod timeout;

pub use cancellable::CancellableTransaction;
pub use timed::transaction_for;
pub use timeout::{
    DEFAULT_TRANSACTION_CLEANUP_TIMEOUT, RollbackConfirmation, RollbackHandle,
    TimedTransactionError, TimeoutPhase, TransactionTimeoutOptions,
};

use failure::Step;
use kxed_core::AppErr;
use sea_orm::{
    DatabaseConnection, DatabaseTransaction, DbErr, IsolationLevel, SqliteTransactionMode,
    TransactionOptions, TransactionTrait,
};
use std::collections::hash_map::RandomState;
use std::future::Future;
use std::hash::BuildHasher;
use std::sync::Arc;
use std::time::{Duration, Instant};

const BUSY: &str = "database_busy";
const FIRST_BACKOFF: Duration = Duration::from_millis(10);
const MAX_BACKOFF: Duration = Duration::from_millis(160);

/// 开启单个数据库事务：不接受隔离级别与只读访问模式参数，永不发送 `SET TRANSACTION ...`（避免被 TiDB Cloud Essential 以 1227 拒绝），SQLite 下自动以 `BEGIN IMMEDIATE` 启动。
pub async fn begin_transaction(db: &DatabaseConnection) -> Result<DatabaseTransaction, AppErr> {
    begin_with_isolation(db, None).await
}

/// 按 `options` 开启单个数据库事务；若 `db` 是已激活并校验通过 TiDB 会话预设（`READ COMMITTED`，公平锁可用时为 `fair_locking = OFF`）的命名连接池，
/// 且仅请求 `IsolationLevel::ReadCommitted`（无额外 `access_mode`），则省略逐笔 `SET TRANSACTION` 往返；预设降级时自动退回逐笔发送。
pub async fn begin_transaction_with_options(
    db: &DatabaseConnection,
    options: TransactionOptions,
) -> Result<DatabaseTransaction, AppErr> {
    open(db, options).await.map_err(|error| {
        failure::report(Step::Begin, &error, false);
        error.into()
    })
}

async fn open(
    db: &DatabaseConnection,
    options: TransactionOptions,
) -> Result<DatabaseTransaction, DbErr> {
    #[cfg(feature = "seaorm-mysql")]
    if sea_orm::ConnectionTrait::get_database_backend(db) == sea_orm::DbBackend::MySql
        && options.isolation_level == Some(IsolationLevel::ReadCommitted)
        && options.access_mode.is_none()
        && let Some(runtime) = crate::seaorm::pool::dialect::lookup_tidb_preset(db)
    {
        if runtime.is_active() {
            let preset_options = TransactionOptions {
                isolation_level: None,
                ..options
            };
            let txn = db
                .begin_with_options(preset_options)
                .await
                .map_err(|error| {
                    crate::seaorm::pool::tidb_preset::enrich_reject_error(error, &runtime)
                })?;
            if runtime.is_active() {
                return Ok(txn);
            }
            // 本次借连/重连期间池已退回逐笔设置：空事务立即回滚并用完整隔离级别重新开启。
            let _ = txn.rollback().await;
            return db.begin_with_options(options).await;
        }
        return db.begin_with_options(options).await.map_err(|error| {
            crate::seaorm::pool::tidb_preset::enrich_reject_error(error, &runtime)
        });
    }
    db.begin_with_options(options).await
}

pub(super) async fn begin_with_isolation(
    db: &DatabaseConnection,
    isolation_level: Option<IsolationLevel>,
) -> Result<DatabaseTransaction, AppErr> {
    begin_transaction_with_options(db, immediate(isolation_level)).await
}

pub(crate) async fn open_immediate(db: &DatabaseConnection) -> Result<DatabaseTransaction, DbErr> {
    open(db, immediate(None)).await
}

fn immediate(isolation_level: Option<IsolationLevel>) -> TransactionOptions {
    TransactionOptions {
        isolation_level,
        sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
        ..TransactionOptions::default()
    }
}

/// 在单个事务内执行 `work` 并提交；遇到 503 `database_busy`（死锁、序列化冲突、锁等待、SQLite BUSY）时回滚并重放，最多尝试 `attempts` 次（`0` 按 1 次计），耗尽后返回末次错误。非冲突错误回滚后直接返回。
/// 事务外副作用须置于本函数成功返回之后；SQLite 事务以 `BEGIN IMMEDIATE` 启动。
/// ```
/// use kxed_core::AppErr;
/// use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
///
/// async fn transfer(db: &DatabaseConnection, amount: i64) -> Result<(), AppErr> {
///     kxed_plugins::seaorm::transaction(db, 3, |txn| async move {
///         let debit = format!("UPDATE accounts SET balance = balance - {amount} WHERE id = 1");
///         txn.execute_unprepared(&debit).await?;
///         let credit = format!("UPDATE accounts SET balance = balance + {amount} WHERE id = 2");
///         txn.execute_unprepared(&credit).await?;
///         Ok(())
///     })
///     .await
/// }
/// ```
pub async fn transaction<T, F, Fut>(
    db: &DatabaseConnection,
    attempts: u32,
    work: F,
) -> Result<T, AppErr>
where
    F: FnMut(Arc<DatabaseTransaction>) -> Fut,
    Fut: Future<Output = Result<T, AppErr>>,
{
    replay(db, attempts, None, work).await
}

/// 退避等待越过 `deadline` 时终止重放，直接返回当次 `database_busy`。
pub(crate) async fn replay<T, F, Fut>(
    db: &DatabaseConnection,
    attempts: u32,
    deadline: Option<Instant>,
    mut work: F,
) -> Result<T, AppErr>
where
    F: FnMut(Arc<DatabaseTransaction>) -> Fut,
    Fut: Future<Output = Result<T, AppErr>>,
{
    let mut attempt = 1;
    let mut backoff = FIRST_BACKOFF;
    loop {
        let Failed { error, database } = match once(db, &mut work).await {
            Ok(value) => return Ok(value),
            Err(failed) => failed,
        };
        let pause = (error.code() == Some(BUSY) && attempt < attempts)
            .then(|| jittered(backoff, attempt))
            .filter(|pause| deadline.is_none_or(|deadline| Instant::now() + *pause < deadline));
        if let Some((step, cause)) = &database {
            failure::report(*step, cause, pause.is_some());
        }
        let Some(pause) = pause else {
            return Err(error);
        };
        tracing::debug!(attempt, "database transaction conflicted; replaying");
        tokio::time::sleep(pause).await;
        backoff = (backoff * 2).min(MAX_BACKOFF);
        attempt += 1;
    }
}

/// 一次尝试的失败；`database` 是开启或提交时的原始错误，是否重放定下来之后才知道按什么级别记。
struct Failed {
    error: AppErr,
    database: Option<(Step, Box<DbErr>)>,
}

impl Failed {
    fn database(step: Step, cause: DbErr) -> Self {
        Self {
            error: cause.clone().into(),
            database: Some((step, Box::new(cause))),
        }
    }
}

impl From<AppErr> for Failed {
    fn from(error: AppErr) -> Self {
        Self {
            error,
            database: None,
        }
    }
}

/// 实际等待落在 `backoff` 的 50% 到 100%：两个冲突事务按同一节奏重放会再次相撞。
fn jittered(backoff: Duration, attempt: u32) -> Duration {
    let unit = (RandomState::new().hash_one(attempt) as f64) / (u64::MAX as f64);
    kxed_utils::retry::BackoffPolicy::new(backoff, backoff)
        .with_jitter(kxed_utils::retry::JitterMode::Equal)
        .delay_for_attempt(0, unit)
}

async fn once<T, F, Fut>(db: &DatabaseConnection, work: &mut F) -> Result<T, Failed>
where
    F: FnMut(Arc<DatabaseTransaction>) -> Fut,
    Fut: Future<Output = Result<T, AppErr>>,
{
    let txn = open(db, immediate(None))
        .await
        .map_err(|error| Failed::database(Step::Begin, error))?;
    let txn = Arc::new(txn);
    let result = Box::pin(work(txn.clone())).await;
    let Ok(txn) = Arc::try_unwrap(txn) else {
        return Err(
            AppErr::invariant("the transaction handle outlived the transaction closure").into(),
        );
    };
    match result {
        Ok(value) => {
            txn.commit()
                .await
                .map_err(|error| Failed::database(Step::Commit, error))?;
            Ok(value)
        }
        Err(error) => {
            if let Err(rollback) = txn.rollback().await {
                super::cause::debug("database transaction rollback failed", &rollback);
            }
            Err(error.into())
        }
    }
}
