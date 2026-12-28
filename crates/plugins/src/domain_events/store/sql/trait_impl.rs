use super::cleanup::{
    delete_expired_inbox_batch_sql, delete_expired_outbox_batch_sql,
    delete_expired_watermark_batch_sql, mark_sent_batch_sql,
};
use super::cleanup_lease::acquire_cleanup_lease_sql;
use super::{
    SqlDomainEventStore, claim_outbox_sql, insert_outbox_in_tx_with_table,
    release_claimed_leases_sql, surrender_leases_sql,
};
use crate::domain_events::error::DomainEventError;
use crate::domain_events::history::{
    MAX_HISTORY_QUERY_LIMIT, OutboxHistoryPage, OutboxHistoryQuery,
};
use crate::domain_events::store::sql_history::query_outbox_history_sql;
use crate::domain_events::store::sql_inbox::{
    commit_inbox_sql, execute_inbox_tx_sql, get_watermark_sql, has_inbox_sql,
};
use crate::domain_events::store::sql_query::{
    list_dead_letters_sql, list_sent_for_replay_sql, retry_all_dead_letters_sql,
    retry_dead_letter_sql,
};
use crate::domain_events::store::{
    CleanupLease, DomainEventStore, InboxCommit, InboxTxBusinessWrite,
};
use crate::domain_events::types::{
    DomainEventEnvelope, InboxOutcome, NewOutboxRecord, OutboxRecord, VersionedKey, WatermarkRecord,
};
use crate::outbox::sql::bounded_error;
use crate::seaorm::sql::statement;
use futures_util::future::BoxFuture;
use sea_orm::{ConnectionTrait, DatabaseConnection, Value};

impl DomainEventStore for SqlDomainEventStore {
    fn is_process_local(&self) -> bool {
        crate::seaorm::is_connection_process_local(&self.db)
    }

    fn check_process_local(&self) -> Result<bool, String> {
        crate::seaorm::check_connection_process_local(&self.db)
    }

    fn sql_outbox_table(&self) -> Option<&str> {
        Some(self.tables.outbox.as_str())
    }

    fn insert_outbox(
        &self,
        record: NewOutboxRecord,
    ) -> BoxFuture<'_, Result<OutboxRecord, DomainEventError>> {
        Box::pin(async move {
            insert_outbox_in_tx_with_table(&self.db, &self.tables.outbox, &record).await
        })
    }

    fn claim_outbox(
        &self,
        owner: &str,
        now_ms: i64,
        lease_until_ms: i64,
        limit: u32,
    ) -> BoxFuture<'_, Result<Vec<OutboxRecord>, DomainEventError>> {
        let owner = owner.to_owned();
        Box::pin(async move {
            self.ensure_partition_index_ready().await?;
            claim_outbox_sql(
                &self.db,
                &self.tables.outbox,
                &self.due_scan,
                &owner,
                now_ms,
                lease_until_ms,
                limit,
            )
            .await
        })
    }

    fn mark_sent(
        &self,
        owner: &str,
        id: i64,
        sent_at_ms: i64,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        let sql = format!(
            "UPDATE {} \
             SET status = 'sent', lease_owner = NULL, lease_until_ms = 0, \
             last_error = NULL, sent_at_ms = ? WHERE id = ? AND lease_owner = ?",
            self.tables.outbox
        );
        let vals = vec![
            Value::from(sent_at_ms),
            Value::from(id),
            Value::from(owner.to_owned()),
        ];
        Box::pin(exec_affected(&self.db, "mark_sent", sql, vals))
    }

    fn mark_sent_batch(
        &self,
        owner: &str,
        ids: &[i64],
        sent_at_ms: i64,
    ) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        let owner = owner.to_owned();
        let ids = ids.to_vec();
        Box::pin(async move {
            mark_sent_batch_sql(&self.db, &self.tables.outbox, &owner, &ids, sent_at_ms).await
        })
    }

    fn reschedule(
        &self,
        owner: &str,
        id: i64,
        next_attempt_at_ms: i64,
        error: &str,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        let sql = format!(
            "UPDATE {} \
             SET lease_owner = NULL, lease_until_ms = 0, next_attempt_at_ms = ?, \
             last_error = ? WHERE id = ? AND lease_owner = ?",
            self.tables.outbox
        );
        let vals = vec![
            Value::from(next_attempt_at_ms),
            Value::from(bounded_error(error)),
            Value::from(id),
            Value::from(owner.to_owned()),
        ];
        Box::pin(exec_affected(&self.db, "reschedule", sql, vals))
    }

    fn mark_dead_letter(
        &self,
        owner: &str,
        id: i64,
        error: &str,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        let sql = format!(
            "UPDATE {} \
             SET status = 'dead_letter', lease_owner = NULL, lease_until_ms = 0, \
             last_error = ? WHERE id = ? AND lease_owner = ?",
            self.tables.outbox
        );
        let vals = vec![
            Value::from(bounded_error(error)),
            Value::from(id),
            Value::from(owner.to_owned()),
        ];
        Box::pin(exec_affected(&self.db, "mark_dead_letter", sql, vals))
    }

    fn surrender_leases(
        &self,
        owner: &str,
        _now_ms: i64,
    ) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        let owner = owner.to_owned();
        Box::pin(async move {
            surrender_leases_sql(&self.db, &self.tables.outbox, &owner)
                .await
                .map_err(|err| DomainEventError::store("surrender_leases", err))
        })
    }

    fn release_claimed_leases(
        &self,
        owner: &str,
        ids: &[i64],
    ) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        let owner = owner.to_owned();
        let ids = ids.to_vec();
        Box::pin(async move {
            release_claimed_leases_sql(&self.db, &self.tables.outbox, &owner, &ids)
                .await
                .map_err(|err| DomainEventError::store("release_claimed_leases", err))
        })
    }

    fn list_dead_letters(
        &self,
        limit: u32,
    ) -> BoxFuture<'_, Result<Vec<OutboxRecord>, DomainEventError>> {
        Box::pin(async move { list_dead_letters_sql(&self.db, &self.tables.outbox, limit).await })
    }

    fn retry_dead_letter(
        &self,
        event_id: &str,
        now_ms: i64,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        let event_id = event_id.to_owned();
        Box::pin(async move {
            retry_dead_letter_sql(&self.db, &self.tables.outbox, &event_id, now_ms).await
        })
    }

    fn retry_all_dead_letters(&self, now_ms: i64) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        Box::pin(
            async move { retry_all_dead_letters_sql(&self.db, &self.tables.outbox, now_ms).await },
        )
    }

    fn list_sent_for_replay(
        &self,
        event_name: &str,
        from_occurred_at_ms: Option<i64>,
        to_occurred_at_ms: Option<i64>,
        limit: u32,
    ) -> BoxFuture<'_, Result<Vec<OutboxRecord>, DomainEventError>> {
        let event_name = event_name.to_owned();
        Box::pin(async move {
            list_sent_for_replay_sql(
                &self.db,
                &self.tables.outbox,
                &event_name,
                from_occurred_at_ms,
                to_occurred_at_ms,
                limit,
            )
            .await
        })
    }

    fn query_outbox_history(
        &self,
        query: OutboxHistoryQuery,
    ) -> BoxFuture<'_, Result<OutboxHistoryPage, DomainEventError>> {
        Box::pin(async move {
            let normalized = query.normalize(MAX_HISTORY_QUERY_LIMIT)?;
            query_outbox_history_sql(&self.db, &self.tables.outbox, &normalized).await
        })
    }

    fn has_inbox_event(
        &self,
        consumer_group: &str,
        source_service: &str,
        event_id: &str,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        let (cg, src, eid) = (
            consumer_group.to_owned(),
            source_service.to_owned(),
            event_id.to_owned(),
        );
        Box::pin(async move { has_inbox_sql(&self.db, &self.tables.inbox, &cg, &src, &eid).await })
    }

    fn get_watermark(
        &self,
        consumer_group: &str,
        entity_key: &str,
    ) -> BoxFuture<'_, Result<Option<WatermarkRecord>, DomainEventError>> {
        let (cg, ek) = (consumer_group.to_owned(), entity_key.to_owned());
        Box::pin(async move { get_watermark_sql(&self.db, &self.tables.watermark, &cg, &ek).await })
    }

    fn commit_inbox(&self, commit: InboxCommit) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        Box::pin(async move {
            commit_inbox_sql(&self.db, &self.tables.inbox, &self.tables.watermark, commit).await
        })
    }

    fn execute_inbox_tx<'a>(
        &'a self,
        consumer_group: &'a str,
        envelope: &'a DomainEventEnvelope,
        versioned_key: Option<VersionedKey>,
        business_write: InboxTxBusinessWrite<'a>,
    ) -> BoxFuture<'a, Result<InboxOutcome, DomainEventError>> {
        Box::pin(async move {
            execute_inbox_tx_sql(
                &self.db,
                &self.tables.inbox,
                &self.tables.watermark,
                consumer_group,
                envelope,
                versioned_key,
                business_write,
            )
            .await
        })
    }

    fn acquire_cleanup_lease(
        &self,
        _owner: &str,
        _now_ms: i64,
        _lease_until_ms: i64,
    ) -> BoxFuture<'_, Result<Option<CleanupLease>, DomainEventError>> {
        Box::pin(async move { acquire_cleanup_lease_sql(&self.db, &self.tables).await })
    }

    fn delete_expired_outbox_batch(
        &self,
        cutoff_ms: i64,
        limit: u32,
    ) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        Box::pin(async move {
            delete_expired_outbox_batch_sql(
                &self.db,
                &self.tables.outbox,
                &self.outbox_cleanup_cursor,
                cutoff_ms,
                limit,
            )
            .await
        })
    }

    fn delete_expired_inbox_batch(
        &self,
        cutoff_ms: i64,
        limit: u32,
    ) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        Box::pin(async move {
            delete_expired_inbox_batch_sql(&self.db, &self.tables.inbox, cutoff_ms, limit).await
        })
    }

    fn delete_expired_watermark_batch(
        &self,
        cutoff_ms: i64,
        limit: u32,
    ) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        Box::pin(async move {
            delete_expired_watermark_batch_sql(
                &self.db,
                &self.tables.watermark,
                &self.watermark_cleanup_cursor,
                cutoff_ms,
                limit,
            )
            .await
        })
    }
}

async fn exec_affected(
    db: &DatabaseConnection,
    op: &'static str,
    sql: String,
    values: Vec<Value>,
) -> Result<bool, DomainEventError> {
    let res = db
        .execute_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(|err| DomainEventError::store(op, err))?;
    Ok(res.rows_affected() > 0)
}
