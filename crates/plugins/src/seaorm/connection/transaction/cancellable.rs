use super::begin_with_isolation;
use super::cancel::cleanup_transaction;
use super::session::{apply_lock_wait_timeout, prepare_session, SessionHandle, SessionRestore};
use super::timeout::{RollbackHandle, DEFAULT_TRANSACTION_CLEANUP_TIMEOUT};
use crate::seaorm::connection::AsConnection;
use kxed_core::AppErr;
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr, ExecResult,
    QueryResult, Statement, TransactionOptions, TransactionTrait,
};
use std::fmt;
use std::future::Future;
use std::ops::Deref;
use std::pin::Pin;
use std::time::Duration;

/// 绑定连接池与服务端会话标识的自管事务守卫；字段顺序保证未恢复会话变量丢弃时先登记隔离票据再释放 `txn`。
pub struct CancellableTransaction {
    db: DatabaseConnection,
    restore: SessionRestore,
    txn: DatabaseTransaction,
    session: SessionHandle,
    cleanup: Duration,
}

impl CancellableTransaction {
    /// 在已经开始的自管事务上提前登记服务端会话标识；`db` 须为开启 `txn` 的同一连接池，且须在执行可能阻塞的语句前调用。
    pub async fn register(
        db: &DatabaseConnection,
        txn: DatabaseTransaction,
    ) -> Result<Self, AppErr> {
        if db.get_database_backend() != txn.get_database_backend() {
            return Err(AppErr::invariant(
                "database connection backend does not match transaction backend",
            ));
        }
        let mut restore = SessionRestore::clean(txn.get_database_backend());
        let session = prepare_session(&txn, &mut restore, None).await?;
        Ok(Self {
            db: db.clone(),
            restore,
            txn,
            session,
            cleanup: DEFAULT_TRANSACTION_CLEANUP_TIMEOUT,
        })
    }

    /// 在 `db` 上开启单个事务并立即登记服务端会话（不发 `SET TRANSACTION`，SQLite 用 `BEGIN IMMEDIATE`）。
    pub async fn begin_on(db: &DatabaseConnection) -> Result<Self, AppErr> {
        let txn = begin_with_isolation(db, None).await?;
        Self::register(db, txn).await
    }

    /// 按自定义 `options` 在 `db` 上开启单个事务并立即登记服务端会话，确保事务与控制连接来自同一连接池。
    pub async fn begin_with_options(
        db: &DatabaseConnection,
        options: TransactionOptions,
    ) -> Result<Self, AppErr> {
        let txn = db.begin_with_options(options).await?;
        Self::register(db, txn).await
    }

    /// 覆盖语句超时后的取消与回滚确认期限；默认 [`DEFAULT_TRANSACTION_CLEANUP_TIMEOUT`]。
    pub fn with_cleanup(mut self, cleanup: Duration) -> Self {
        self.cleanup = cleanup;
        self
    }

    /// 为本事务单独设置连接局部锁等待上限（MySQL/TiDB 设会话级 `innodb_lock_wait_timeout` 并向上取整至 `1..=3600` 秒，
    /// 提交/回滚/取消前自动恢复原值；PostgreSQL 为 `SET LOCAL lock_timeout`；不修改全局配置）。
    pub async fn set_lock_wait_timeout(&mut self, timeout: Duration) -> Result<(), AppErr> {
        apply_lock_wait_timeout(&self.txn, &mut self.restore, timeout).await
    }

    pub const fn cleanup_timeout(&self) -> Duration {
        self.cleanup
    }

    pub fn transaction(&self) -> &DatabaseTransaction {
        &self.txn
    }

    /// 当前后端是否支持经独立控制连接跨连接取消在途语句（MySQL/TiDB、PostgreSQL 支持，SQLite 不支持）。
    pub const fn supports_cancel(&self) -> bool {
        self.session.supports_cancel()
    }

    /// 取消在途语句并确认回滚后，是否可确定服务端不会再替本事务加锁（TiDB 需成功关闭会话级 fair locking）。
    pub const fn can_confirm_after_cancel(&self) -> bool {
        self.session.can_confirm_after_cancel()
    }

    #[cfg(all(test, feature = "seaorm-mysql"))]
    pub(crate) fn force_fair_locking_unconfirmed_for_test(&mut self) {
        self.session.mark_fair_locking_unconfirmed();
    }

    /// 正常提交事务（先恢复本事务修改的会话变量）；与 [`DatabaseTransaction::commit`] 用法兼容。
    pub async fn commit(mut self) -> Result<(), DbErr> {
        if self.restore.is_dirty() {
            self.restore.restore_now(&self.txn).await?;
        }
        self.txn.commit().await
    }

    /// 正常回滚事务（无在途阻塞语句时，先恢复本事务修改的会话变量）；与 [`DatabaseTransaction::rollback`] 用法兼容。
    pub async fn rollback(mut self) -> Result<(), DbErr> {
        if self.restore.is_dirty() {
            self.restore.restore_now(&self.txn).await?;
        }
        self.txn.rollback().await
    }

    /// 消耗本事务，立即在后台发送在途语句取消、排空同步校验并等待 `ROLLBACK` 确认；无法确认无残余锁或失败时隔离连接并终止会话。
    pub fn cancel_and_rollback(self) -> RollbackHandle {
        let cleanup = self.cleanup;
        self.cancel_and_rollback_within(cleanup)
    }

    /// 与 [`Self::cancel_and_rollback`] 相同，允许为本次清理单独指定超时上限。
    pub fn cancel_and_rollback_within(self, cleanup: Duration) -> RollbackHandle {
        RollbackHandle::spawn(cleanup_transaction(
            self.db,
            self.txn,
            self.session,
            self.restore,
            cleanup,
            true,
        ))
    }
}

impl Deref for CancellableTransaction {
    type Target = DatabaseTransaction;

    fn deref(&self) -> &Self::Target {
        &self.txn
    }
}

impl AsRef<DatabaseTransaction> for CancellableTransaction {
    fn as_ref(&self) -> &DatabaseTransaction {
        &self.txn
    }
}

impl AsConnection for CancellableTransaction {
    type Connection = DatabaseTransaction;

    fn as_connection(&self) -> &Self::Connection {
        &self.txn
    }
}

impl fmt::Debug for CancellableTransaction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CancellableTransaction")
            .field("backend", &self.txn.get_database_backend())
            .field("supports_cancel", &self.session.supports_cancel())
            .field(
                "can_confirm_after_cancel",
                &self.session.can_confirm_after_cancel(),
            )
            .field("cleanup", &self.cleanup)
            .finish_non_exhaustive()
    }
}

impl ConnectionTrait for CancellableTransaction {
    fn get_database_backend(&self) -> DbBackend {
        self.txn.get_database_backend()
    }

    fn execute_raw<'life0, 'async_trait>(
        &'life0 self,
        stmt: Statement,
    ) -> Pin<Box<dyn Future<Output = Result<ExecResult, DbErr>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.txn.execute_raw(stmt)
    }

    fn execute_unprepared<'life0, 'life1, 'async_trait>(
        &'life0 self,
        sql: &'life1 str,
    ) -> Pin<Box<dyn Future<Output = Result<ExecResult, DbErr>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        self.txn.execute_unprepared(sql)
    }

    fn query_one_raw<'life0, 'async_trait>(
        &'life0 self,
        stmt: Statement,
    ) -> Pin<Box<dyn Future<Output = Result<Option<QueryResult>, DbErr>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.txn.query_one_raw(stmt)
    }

    fn query_all_raw<'life0, 'async_trait>(
        &'life0 self,
        stmt: Statement,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<QueryResult>, DbErr>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.txn.query_all_raw(stmt)
    }
}

#[cfg(feature = "seaorm-stream")]
impl sea_orm::StreamTrait for CancellableTransaction {
    type Stream<'a> = <DatabaseTransaction as sea_orm::StreamTrait>::Stream<'a>;

    fn get_database_backend(&self) -> DbBackend {
        ConnectionTrait::get_database_backend(&self.txn)
    }

    fn stream_raw<'a>(
        &'a self,
        stmt: Statement,
    ) -> Pin<Box<dyn Future<Output = Result<Self::Stream<'a>, DbErr>> + 'a + Send>> {
        self.txn.stream_raw(stmt)
    }
}
