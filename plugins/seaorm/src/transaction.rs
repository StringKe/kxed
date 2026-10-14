use kxed_core::AppErr;
use sea_orm::{
    DatabaseConnection, DatabaseTransaction, SqliteTransactionMode, TransactionOptions,
    TransactionTrait,
};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

const BUSY: &str = "database_busy";
const FIRST_BACKOFF: Duration = Duration::from_millis(10);
const MAX_BACKOFF: Duration = Duration::from_millis(160);

/// 在一个事务里执行 `work` 并提交；`work` 或提交得到 503 `database_busy`（死锁、序列化冲突、锁等待、SQLite BUSY）时回滚，
/// 整段重放，最多执行 `attempts` 次（`0` 按 1 次算），用尽时返回最后一次的错误。其余错误回滚后原样返回，不重放。
/// `work` 会被执行多次，事务之外的副作用（发消息、调外部接口）放到返回之后。SQLite 上事务以 `BEGIN IMMEDIATE` 开始。
/// ```
/// use kxed_core::AppErr;
/// use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
///
/// async fn transfer(db: &DatabaseConnection, amount: i64) -> Result<(), AppErr> {
///     kxed_plugin_seaorm::transaction(db, 3, |txn| async move {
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
    mut work: F,
) -> Result<T, AppErr>
where
    F: FnMut(Arc<DatabaseTransaction>) -> Fut,
    Fut: Future<Output = Result<T, AppErr>>,
{
    let mut attempt = 1;
    let mut backoff = FIRST_BACKOFF;
    loop {
        match once(db, &mut work).await {
            Err(error) if error.code() == Some(BUSY) && attempt < attempts => {
                tracing::debug!(attempt, "database transaction conflicted; replaying");
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(MAX_BACKOFF);
                attempt += 1;
            }
            done => return done,
        }
    }
}

async fn once<T, F, Fut>(db: &DatabaseConnection, work: &mut F) -> Result<T, AppErr>
where
    F: FnMut(Arc<DatabaseTransaction>) -> Fut,
    Fut: Future<Output = Result<T, AppErr>>,
{
    let options = TransactionOptions {
        sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
        ..TransactionOptions::default()
    };
    let txn = Arc::new(db.begin_with_options(options).await?);
    let result = work(txn.clone()).await;
    let Ok(txn) = Arc::try_unwrap(txn) else {
        return Err(AppErr::internal(
            "the transaction handle outlived the transaction closure",
        ));
    };
    match result {
        Ok(value) => {
            txn.commit().await?;
            Ok(value)
        }
        Err(error) => {
            if let Err(rollback) = txn.rollback().await {
                crate::cause::debug("database transaction rollback failed", &rollback);
            }
            Err(error)
        }
    }
}
