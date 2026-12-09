use super::outbox::OutboxDelivery;
use super::sql::{begin, failed, int, statement, text};
use super::{backlog, dead_letter, dead_prune, notifications, outbox, schema, ChannelStatus, DeadLetter, DeadLetterReplay, NotifyTables};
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
    pub fn migrations_for(tables: NotifyTables) -> Result<Vec<Box<dyn MigrationTrait>>, NotifyError> {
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
        for row in &batch.deliveries {
            outbox::insert(conn, &self.tables.outbox, row, batch.created_at_ms).await?;
        }
        Ok(())
    }
}

impl NotifyStoreBackend for SqlNotifyStore {
    fn insert_notification_batch(
        &self,
        batch: NewNotification,
    ) -> NotifyStoreFuture<'_, Result<(), NotifyError>> {
        Box::pin(async move {
            let transaction = begin(&self.db).await?;
            self.write_batch(&transaction, &batch).await?;
            transaction
                .commit()
                .await
                .map_err(failed("notification commit"))
        })
    }

    fn insert_notification_batch_in_txn<'a>(
        &'a self,
        txn: &'a DatabaseTransaction,
        batch: NewNotification,
    ) -> NotifyStoreFuture<'a, Result<(), NotifyError>> {
        Box::pin(async move { self.write_batch(txn, &batch).await })
    }

    fn page_notifications<'a>(
        &'a self,
        of: &'a Recipient,
        unread_only: bool,
        before: Option<&'a str>,
        limit: u64,
    ) -> NotifyStoreFuture<'a, Result<Vec<DatabaseNotification>, NotifyError>> {
        Box::pin(notifications::page(
            &*self.db,
            &self.tables.notifications,
            of,
            unread_only,
            before,
            limit,
        ))
    }

    fn unread_count<'a>(
        &'a self,
        of: &'a Recipient,
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
        Box::pin(notifications::unread_count(
            &*self.db,
            &self.tables.notifications,
            of,
        ))
    }

    fn mark_read<'a>(
        &'a self,
        of: &'a Recipient,
        id: Option<&'a str>,
        now_ms: i64,
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
        Box::pin(notifications::mark_read(
            &*self.db,
            &self.tables.notifications,
            of,
            id,
            now_ms,
        ))
    }

    fn delete_notification<'a>(
        &'a self,
        of: &'a Recipient,
        id: &'a str,
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
        Box::pin(notifications::delete(
            &*self.db,
            &self.tables.notifications,
            of,
            id,
        ))
    }

    fn claim_outbox<'a>(
        &'a self,
        token: &'a str,
        now_ms: i64,
        lease_until_ms: i64,
        limit: u32,
    ) -> NotifyStoreFuture<'a, Result<Vec<OutboxDelivery>, NotifyError>> {
        Box::pin(outbox::claim(
            &*self.db,
            &self.tables.outbox,
            token,
            now_ms,
            lease_until_ms,
            limit,
        ))
    }

    fn delete_claimed_outbox<'a>(
        &'a self,
        token: &'a str,
        ids: &'a [i64],
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
        Box::pin(outbox::delete(&*self.db, &self.tables.outbox, token, ids))
    }

    fn release_claimed_outbox<'a>(
        &'a self,
        token: &'a str,
        ids: &'a [i64],
        retry_at_ms: i64,
        error: &'a str,
        refund: bool,
    ) -> NotifyStoreFuture<'a, Result<(), NotifyError>> {
        Box::pin(outbox::release(
            &*self.db,
            &self.tables.outbox,
            token,
            ids,
            retry_at_ms,
            error,
            refund,
        ))
    }

    fn surrender_outbox<'a>(
        &'a self,
        tokens: &'a [String],
        now_ms: i64,
    ) -> NotifyStoreFuture<'a, Result<(), NotifyError>> {
        Box::pin(outbox::surrender(
            &*self.db,
            &self.tables.outbox,
            tokens,
            now_ms,
        ))
    }

    fn move_claimed_to_dead_letter<'a>(
        &'a self,
        token: &'a str,
        dead: &'a [(OutboxDelivery, String)],
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
        Box::pin(dead_letter::move_claimed(
            &self.db,
            &self.tables,
            token,
            dead,
        ))
    }

    fn list_dead_letters<'a>(
        &'a self,
        channel: Option<&'a str>,
        after: Option<u64>,
        limit: u64,
    ) -> NotifyStoreFuture<'a, Result<Vec<DeadLetter>, NotifyError>> {
        Box::pin(dead_letter::list(
            &*self.db,
            &self.tables.dead_letter,
            channel,
            after,
            limit,
        ))
    }

    fn replay_dead_letters<'a>(
        &'a self,
        channel: Option<&'a str>,
        after: Option<u64>,
        max_rows: u64,
    ) -> NotifyStoreFuture<'a, DeadLetterReplay> {
        Box::pin(dead_letter::replay(
            &self.db,
            &self.tables,
            channel,
            after,
            max_rows,
        ))
    }

    fn replay_dead_letters_by_id<'a>(
        &'a self,
        ids: &'a [u64],
    ) -> NotifyStoreFuture<'a, DeadLetterReplay> {
        Box::pin(dead_letter::replay_ids(&self.db, &self.tables, ids))
    }

    fn purge_dead_letters<'a>(
        &'a self,
        ids: &'a [u64],
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
        Box::pin(dead_prune::purge(&*self.db, &self.tables.dead_letter, ids))
    }

    fn prune_dead_letters(
        &self,
        before: SystemTime,
        limit: usize,
    ) -> NotifyStoreFuture<'_, Result<u64, NotifyError>> {
        Box::pin(dead_prune::prune(
            &*self.db,
            &self.tables.dead_letter,
            before,
            limit,
        ))
    }

    fn channel_status<'a>(
        &'a self,
        registered_channels: &'a [String],
    ) -> NotifyStoreFuture<'a, Result<Vec<ChannelStatus>, NotifyError>> {
        Box::pin(async move {
            let mut channels = backlog::exact(
                &*self.db,
                &self.tables.outbox,
                registered_channels.iter().map(String::as_str),
            )
            .await?;
            let dead = format!(
                "SELECT channel, COUNT(*) FROM {} GROUP BY channel",
                self.tables.dead_letter
            );
            let backend = self.db.get_database_backend();
            let rows = self.db.query_all_raw(statement(backend, &dead, Vec::new()));
            for row in rows.await.map_err(failed("notify status"))? {
                let channel = text(&row, 0)?;
                let count = u64::try_from(int(&row, 1)?).unwrap_or_default();
                match channels.iter_mut().find(|status| status.channel == channel) {
                    Some(status) => status.dead_letters = count,
                    None => channels.push(ChannelStatus {
                        channel,
                        pending: 0,
                        oldest_pending: None,
                        dead_letters: count,
                    }),
                }
            }
            channels.sort_by(|left, right| left.channel.cmp(&right.channel));
            Ok(channels)
        })
    }

    fn channel_backlog<'a>(
        &'a self,
        known_channels: &'a [String],
        cap: u64,
    ) -> NotifyStoreFuture<'a, Result<Vec<ChannelStatus>, NotifyError>> {
        Box::pin(backlog::bounded(
            &*self.db,
            &self.tables.outbox,
            cap,
            known_channels.iter().map(String::as_str),
        ))
    }

    fn check_ready(&self) -> NotifyStoreFuture<'_, Result<(), NotifyError>> {
        Box::pin(async move {
            for probe in schema::probes(&self.tables) {
                self.db
                    .execute_unprepared(&probe)
                    .await
                    .map_err(failed("notify table check"))?;
            }
            Ok(())
        })
    }

    fn database(&self) -> Option<&Arc<DatabaseConnection>> {
        Some(&self.db)
    }
}
