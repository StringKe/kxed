use super::{NewNotification, NotifyStoreBackend, NotifyStoreFuture, SqlNotifyStore};
use crate::notify::store::outbox::OutboxDelivery;
use crate::notify::store::sql::{begin, failed, int, statement, text};
use crate::notify::store::{
    ChannelStatus, DeadLetter, DeadLetterReplay, backlog, dead_letter, dead_prune, notifications,
    outbox, schema,
};
use crate::notify::{DatabaseNotification, NotifyError, Recipient};
use crate::seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, TransactionTrait,
};
use std::sync::Arc;
use std::time::SystemTime;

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

    fn supports_isolated_txn_writes(&self) -> bool {
        true
    }

    fn insert_notification_batch_isolated_in_txn<'a>(
        &'a self,
        txn: &'a DatabaseTransaction,
        batch: NewNotification,
    ) -> NotifyStoreFuture<'a, Result<(), NotifyError>> {
        Box::pin(async move {
            let savepoint = txn
                .begin()
                .await
                .map_err(failed("notification savepoint begin"))?;
            match self.write_batch(&savepoint, &batch).await {
                Ok(()) => savepoint
                    .commit()
                    .await
                    .map_err(failed("notification savepoint release")),
                Err(err) => {
                    if let Err(rollback_err) = savepoint.rollback().await {
                        return Err(NotifyError::database(
                            "notification savepoint rollback",
                            &rollback_err,
                        ));
                    }
                    Err(err)
                }
            }
        })
    }

    fn insert_notification_batches(
        &self,
        batches: Vec<NewNotification>,
    ) -> NotifyStoreFuture<'_, Result<(), NotifyError>> {
        Box::pin(async move {
            if batches.is_empty() {
                return Ok(());
            }
            let transaction = begin(&self.db).await?;
            self.write_batches(&transaction, &batches).await?;
            transaction
                .commit()
                .await
                .map_err(failed("notification commit"))
        })
    }

    fn insert_notification_batches_in_txn<'a>(
        &'a self,
        txn: &'a DatabaseTransaction,
        batches: Vec<NewNotification>,
    ) -> NotifyStoreFuture<'a, Result<(), NotifyError>> {
        Box::pin(async move {
            if batches.is_empty() {
                return Ok(());
            }
            self.write_batches(txn, &batches).await
        })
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
