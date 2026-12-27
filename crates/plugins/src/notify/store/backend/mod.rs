mod sql;

use super::outbox::OutboxDelivery;
use super::{
    ChannelStatus, DeadLetter, DeadLetterReplay, NotifyTables, notifications, outbox, schema,
};
use crate::notify::{DatabaseNotification, NotifyError, Recipient};
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction};
use crate::seaorm::sea_orm_migration::MigrationTrait;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::SystemTime;

/// `NotifyStoreBackend` 异步方法返回类型。
pub type NotifyStoreFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 单次发送需要落库的站内信与 outbox 投递批次。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewNotification {
    pub id: String,
    pub recipient: Recipient,
    pub name: String,
    pub database_body: Option<String>,
    pub deliveries: Vec<OutboxDelivery>,
    pub created_at_ms: i64,
    /// 最早允许 relay 认领的毫秒时间戳（0 表示立即投递，直接落入 outbox `lease_until` 列）。
    pub deliver_at_ms: i64,
}

/// 通知存储后端契约：覆盖站内信读写、outbox 写入/认领/结算与死信管理。
pub trait NotifyStoreBackend: Send + Sync + 'static {
    /// 原子写入一次通知的站内信（如有）与全部 outbox 行（如有）。
    fn insert_notification_batch(
        &self,
        batch: NewNotification,
    ) -> NotifyStoreFuture<'_, Result<(), NotifyError>>;

    /// 在调用方提供的 SQL 事务中写入通知批次；非 SQL 自定义后端默认不支持。
    fn insert_notification_batch_in_txn<'a>(
        &'a self,
        _txn: &'a DatabaseTransaction,
        _batch: NewNotification,
    ) -> NotifyStoreFuture<'a, Result<(), NotifyError>> {
        Box::pin(std::future::ready(Err(NotifyError::invalid(
            "the configured notify store backend does not support SQL transactions (.within)",
        ))))
    }

    /// 是否支持在调用方提供的 SQL 事务内按单收件人隔离写入（如 savepoint）；默认返回 `false`。
    fn supports_isolated_txn_writes(&self) -> bool {
        false
    }

    /// 在调用方提供的 SQL 事务内以单收件人隔离单元（如 savepoint）写入通知批次：失败时不得留下该收件人的站内信或待投递记录；不支持隔离的后端默认拒绝。
    fn insert_notification_batch_isolated_in_txn<'a>(
        &'a self,
        _txn: &'a DatabaseTransaction,
        _batch: NewNotification,
    ) -> NotifyStoreFuture<'a, Result<(), NotifyError>> {
        Box::pin(std::future::ready(Err(NotifyError::invalid(
            "the configured notify store backend does not support isolated per-recipient writes within a SQL transaction (notify_many().within().send_individually())",
        ))))
    }

    /// 批量原子写入多条通知（供 `ctx.notify_many` 使用）；未实现原子批量的自定义后端默认在写前拒绝，SQL 后端覆写为单事务 multi-row INSERT。
    fn insert_notification_batches(
        &self,
        _batches: Vec<NewNotification>,
    ) -> NotifyStoreFuture<'_, Result<(), NotifyError>> {
        Box::pin(std::future::ready(Err(NotifyError::invalid(
            "the configured notify store backend does not support atomic batch writes (notify_many)",
        ))))
    }

    /// 在调用方提供的 SQL 事务中批量原子写入多条通知；未实现该能力的自定义后端默认在写前拒绝。
    fn insert_notification_batches_in_txn<'a>(
        &'a self,
        _txn: &'a DatabaseTransaction,
        _batches: Vec<NewNotification>,
    ) -> NotifyStoreFuture<'a, Result<(), NotifyError>> {
        Box::pin(std::future::ready(Err(NotifyError::invalid(
            "the configured notify store backend does not support atomic SQL transaction batch writes (notify_many().within)",
        ))))
    }

    fn page_notifications<'a>(
        &'a self,
        of: &'a Recipient,
        unread_only: bool,
        before: Option<&'a str>,
        limit: u64,
    ) -> NotifyStoreFuture<'a, Result<Vec<DatabaseNotification>, NotifyError>>;

    fn unread_count<'a>(
        &'a self,
        of: &'a Recipient,
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>>;

    fn mark_read<'a>(
        &'a self,
        of: &'a Recipient,
        id: Option<&'a str>,
        now_ms: i64,
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>>;

    fn delete_notification<'a>(
        &'a self,
        of: &'a Recipient,
        id: &'a str,
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>>;

    fn claim_outbox<'a>(
        &'a self,
        token: &'a str,
        now_ms: i64,
        lease_until_ms: i64,
        limit: u32,
    ) -> NotifyStoreFuture<'a, Result<Vec<OutboxDelivery>, NotifyError>>;

    fn delete_claimed_outbox<'a>(
        &'a self,
        token: &'a str,
        ids: &'a [i64],
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>>;

    fn release_claimed_outbox<'a>(
        &'a self,
        token: &'a str,
        ids: &'a [i64],
        retry_at_ms: i64,
        error: &'a str,
        refund: bool,
    ) -> NotifyStoreFuture<'a, Result<(), NotifyError>>;

    fn surrender_outbox<'a>(
        &'a self,
        tokens: &'a [String],
        now_ms: i64,
    ) -> NotifyStoreFuture<'a, Result<(), NotifyError>>;

    fn move_claimed_to_dead_letter<'a>(
        &'a self,
        token: &'a str,
        dead: &'a [(OutboxDelivery, String)],
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>>;

    fn list_dead_letters<'a>(
        &'a self,
        channel: Option<&'a str>,
        after: Option<u64>,
        limit: u64,
    ) -> NotifyStoreFuture<'a, Result<Vec<DeadLetter>, NotifyError>>;

    fn replay_dead_letters<'a>(
        &'a self,
        channel: Option<&'a str>,
        after: Option<u64>,
        max_rows: u64,
    ) -> NotifyStoreFuture<'a, DeadLetterReplay>;

    fn replay_dead_letters_by_id<'a>(
        &'a self,
        ids: &'a [u64],
    ) -> NotifyStoreFuture<'a, DeadLetterReplay>;

    fn purge_dead_letters<'a>(
        &'a self,
        ids: &'a [u64],
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>>;

    fn prune_dead_letters(
        &self,
        before: SystemTime,
        limit: usize,
    ) -> NotifyStoreFuture<'_, Result<u64, NotifyError>>;

    fn channel_status<'a>(
        &'a self,
        registered_channels: &'a [String],
    ) -> NotifyStoreFuture<'a, Result<Vec<ChannelStatus>, NotifyError>>;

    fn channel_backlog<'a>(
        &'a self,
        known_channels: &'a [String],
        cap: u64,
    ) -> NotifyStoreFuture<'a, Result<Vec<ChannelStatus>, NotifyError>>;

    /// 启动自检（SQL 实现校验三张表与列齐全；自定义后端默认就绪）。
    fn check_ready(&self) -> NotifyStoreFuture<'_, Result<(), NotifyError>> {
        Box::pin(std::future::ready(Ok(())))
    }

    /// 底层 SQL 连接（仅 SQL 后端返回 `Some`）。
    fn database(&self) -> Option<&Arc<DatabaseConnection>> {
        None
    }
}

/// 基于 SeaORM 的默认 SQL 通知存储实现，支持自定义 [`NotifyTables`]。
#[derive(Clone)]
pub struct SqlNotifyStore {
    db: Arc<DatabaseConnection>,
    tables: NotifyTables,
}

impl SqlNotifyStore {
    /// 使用默认表名（`kxed_notifications`、`kxed_notify_outbox`、`kxed_notify_dead_letter`）构造 SQL 后端。
    pub fn new(db: Arc<DatabaseConnection>) -> Self {
        Self {
            db,
            tables: NotifyTables::default(),
        }
    }

    /// 使用自定义表名构造 SQL 后端并校验表名合法性与互不重复。
    pub fn with_tables(
        db: Arc<DatabaseConnection>,
        tables: NotifyTables,
    ) -> Result<Self, NotifyError> {
        tables.validate()?;
        Ok(Self { db, tables })
    }

    pub fn database(&self) -> &Arc<DatabaseConnection> {
        &self.db
    }

    pub fn tables(&self) -> &NotifyTables {
        &self.tables
    }

    /// 默认三张表的 SeaORM 迁移。
    pub fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        schema::migrations_unchecked(NotifyTables::default())
    }

    /// 指定 [`NotifyTables`] 的 SeaORM 迁移。
    pub fn migrations_for(
        tables: NotifyTables,
    ) -> Result<Vec<Box<dyn MigrationTrait>>, NotifyError> {
        tables.validate()?;
        Ok(schema::migrations_unchecked(tables))
    }

    pub(crate) fn migrations_unchecked(tables: NotifyTables) -> Vec<Box<dyn MigrationTrait>> {
        schema::migrations_unchecked(tables)
    }

    async fn write_batch<C: ConnectionTrait>(
        &self,
        conn: &C,
        batch: &NewNotification,
    ) -> Result<(), NotifyError> {
        if let Some(body) = &batch.database_body {
            notifications::insert(
                conn,
                &self.tables.notifications,
                &batch.id,
                &batch.recipient,
                &batch.name,
                body,
                batch.created_at_ms,
            )
            .await?;
        }
        let rows: Vec<_> = batch
            .deliveries
            .iter()
            .map(|row| outbox::OutboxInsertRow {
                row,
                created_at: batch.created_at_ms,
                lease_until: batch.deliver_at_ms,
            })
            .collect();
        outbox::insert_many(conn, &self.tables.outbox, &rows).await?;
        Ok(())
    }

    async fn write_batches<C: ConnectionTrait>(
        &self,
        conn: &C,
        batches: &[NewNotification],
    ) -> Result<(), NotifyError> {
        let mut db_rows = Vec::new();
        let mut outbox_rows = Vec::new();
        for batch in batches {
            if let Some(body) = &batch.database_body {
                db_rows.push(notifications::NotificationInsertRow {
                    id: &batch.id,
                    to: &batch.recipient,
                    name: &batch.name,
                    body,
                    created_at: batch.created_at_ms,
                });
            }
            for row in &batch.deliveries {
                outbox_rows.push(outbox::OutboxInsertRow {
                    row,
                    created_at: batch.created_at_ms,
                    lease_until: batch.deliver_at_ms,
                });
            }
        }
        notifications::insert_many(conn, &self.tables.notifications, &db_rows).await?;
        outbox::insert_many(conn, &self.tables.outbox, &outbox_rows).await?;
        Ok(())
    }
}
