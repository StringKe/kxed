use super::{SearchSyncStore, SyncStoreFuture};
use crate::seaorm::sea_orm::{DatabaseConnection, DatabaseTransaction};
use crate::search::SearchError;
use crate::search::sync::dead_letter::{self, DeadLetter, DeadLetterEntry, DeadLetterReplay};
use crate::search::sync::outbox::{self, ClaimedChange};
use crate::search::sync::progress::{self, ImportProgress, SyncFence};
use crate::search::sync::schema;
use crate::search::sync::sql::{begin, failed};
use crate::search::sync::status::{self, OutboxBacklog, SyncStatus};
use crate::search::sync::tables::SearchSyncTables;
use std::collections::HashMap;
use std::sync::Arc;

/// 基于 SeaORM 的默认检索同步存储实现，支持自定义 [`SearchSyncTables`] 表名配置。
#[derive(Clone)]
pub struct SqlSearchSyncStore {
    db: Arc<DatabaseConnection>,
    tables: SearchSyncTables,
}

impl SqlSearchSyncStore {
    pub fn new(db: Arc<DatabaseConnection>, tables: SearchSyncTables) -> Result<Self, SearchError> {
        tables.validate()?;
        Ok(Self { db, tables })
    }

    pub(crate) fn with_default_tables(db: Arc<DatabaseConnection>) -> Self {
        Self {
            db,
            tables: SearchSyncTables::default(),
        }
    }

    pub fn db(&self) -> &Arc<DatabaseConnection> {
        &self.db
    }

    pub fn tables(&self) -> &SearchSyncTables {
        &self.tables
    }
}

impl SearchSyncStore for SqlSearchSyncStore {
    fn sql_tables(&self) -> Option<&SearchSyncTables> {
        Some(&self.tables)
    }

    fn migrate(&self) -> SyncStoreFuture<'_, Result<(), SearchError>> {
        Box::pin(async move { schema::migrate_tables(&self.db, &self.tables).await })
    }

    fn record_changes<'a>(
        &'a self,
        changes: &'a [(String, String)],
    ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
        Box::pin(async move {
            if changes.is_empty() {
                return Ok(());
            }
            let transaction = begin(&self.db).await?;
            outbox::record(&transaction, &self.tables, changes).await?;
            transaction
                .commit()
                .await
                .map_err(failed("search outbox write"))
        })
    }

    fn record_changes_in_tx<'a>(
        &'a self,
        txn: &'a DatabaseTransaction,
        changes: &'a [(String, String)],
    ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
        Box::pin(async move { outbox::record(txn, &self.tables, changes).await })
    }

    fn claim<'a>(
        &'a self,
        token: &'a str,
        now_ms: i64,
        lease_until_ms: i64,
        limit: u32,
    ) -> SyncStoreFuture<'a, Result<Vec<ClaimedChange>, SearchError>> {
        Box::pin(async move {
            outbox::claim(
                &*self.db,
                &self.tables,
                token,
                now_ms,
                lease_until_ms,
                limit,
            )
            .await
        })
    }

    fn delete_claimed<'a>(
        &'a self,
        token: &'a str,
        ids: &'a [i64],
    ) -> SyncStoreFuture<'a, Result<u64, SearchError>> {
        Box::pin(async move { outbox::delete(&*self.db, &self.tables, token, ids).await })
    }

    fn release_claimed<'a>(
        &'a self,
        token: &'a str,
        ids: &'a [i64],
        retry_at_ms: i64,
        error: &'a str,
        refund: bool,
    ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
        Box::pin(async move {
            outbox::release(
                &*self.db,
                &self.tables,
                token,
                ids,
                retry_at_ms,
                error,
                refund,
            )
            .await
        })
    }

    fn surrender<'a>(
        &'a self,
        tokens: &'a [String],
        kept: &'a [i64],
        now_ms: i64,
    ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
        Box::pin(
            async move { outbox::surrender(&*self.db, &self.tables, tokens, kept, now_ms).await },
        )
    }

    fn reissue<'a>(
        &'a self,
        token: &'a str,
        index: &'a str,
        keys: &'a [String],
        ids: &'a [i64],
    ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
        Box::pin(
            async move { outbox::reissue(&*self.db, &self.tables, token, index, keys, ids).await },
        )
    }

    fn pending_upto<'a>(
        &'a self,
        index: &'a str,
        seq: i64,
    ) -> SyncStoreFuture<'a, Result<u64, SearchError>> {
        Box::pin(async move { outbox::pending_upto(&*self.db, &self.tables, index, seq).await })
    }

    fn move_claimed_to_dead_letter<'a>(
        &'a self,
        token: &'a str,
        dead: Vec<(DeadLetterEntry, Vec<i64>)>,
    ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
        Box::pin(
            async move { dead_letter::move_claimed(&self.db, &self.tables, token, dead).await },
        )
    }

    fn list_dead_letters<'a>(
        &'a self,
        index: &'a str,
        after: Option<u64>,
        limit: u64,
    ) -> SyncStoreFuture<'a, Result<Vec<DeadLetter>, SearchError>> {
        Box::pin(
            async move { dead_letter::list(&*self.db, &self.tables, index, after, limit).await },
        )
    }

    fn replay_dead_letters<'a>(
        &'a self,
        index: &'a str,
        after: Option<u64>,
        max_rows: u64,
    ) -> SyncStoreFuture<'a, DeadLetterReplay> {
        Box::pin(async move {
            dead_letter::replay(&self.db, &self.tables, index, after, max_rows).await
        })
    }

    fn replay_dead_letters_by_id<'a>(
        &'a self,
        index: &'a str,
        ids: &'a [u64],
    ) -> SyncStoreFuture<'a, DeadLetterReplay> {
        Box::pin(async move { dead_letter::replay_ids(&self.db, &self.tables, index, ids).await })
    }

    fn sync_status<'a>(
        &'a self,
        index: &'a str,
    ) -> SyncStoreFuture<'a, Result<SyncStatus, SearchError>> {
        Box::pin(async move { status::status(&*self.db, &self.tables, index).await })
    }

    fn outbox_backlogs(
        &self,
    ) -> SyncStoreFuture<'_, Result<HashMap<String, OutboxBacklog>, SearchError>> {
        Box::pin(async move { status::outbox_backlogs(&*self.db, &self.tables).await })
    }

    fn fences(&self) -> SyncStoreFuture<'_, Result<HashMap<String, SyncFence>, SearchError>> {
        Box::pin(async move { progress::fences(&*self.db, &self.tables).await })
    }

    fn allocate_seq(&self) -> SyncStoreFuture<'_, Result<i64, SearchError>> {
        Box::pin(async move { progress::allocate_seq(&self.db).await })
    }

    fn start_import<'a>(
        &'a self,
        index: &'a str,
        target: &'a str,
    ) -> SyncStoreFuture<'a, Result<ImportProgress, SearchError>> {
        Box::pin(async move { progress::start(&self.db, &self.tables, index, target).await })
    }

    fn load_progress<'a>(
        &'a self,
        target: &'a str,
    ) -> SyncStoreFuture<'a, Result<Option<ImportProgress>, SearchError>> {
        Box::pin(async move { progress::load(&*self.db, &self.tables, target).await })
    }

    fn running_rebuild<'a>(
        &'a self,
        index: &'a str,
    ) -> SyncStoreFuture<'a, Result<Option<ImportProgress>, SearchError>> {
        Box::pin(async move { progress::running_rebuild(&*self.db, &self.tables, index).await })
    }

    fn commit_import_page<'a>(
        &'a self,
        target: &'a str,
        started_seq: u64,
        last_key: &'a str,
        from_rows: u64,
        scanned_rows: u64,
        changed: &'a [(String, String)],
        dead: &'a [DeadLetterEntry],
    ) -> SyncStoreFuture<'a, Result<bool, SearchError>> {
        Box::pin(async move {
            let transaction = begin(&self.db).await?;
            outbox::record(&transaction, &self.tables, changed).await?;
            let advanced = progress::advance(
                &transaction,
                &self.tables,
                target,
                started_seq,
                last_key,
                from_rows,
                scanned_rows,
            )
            .await?;
            if advanced {
                dead_letter::insert(&transaction, &self.tables, dead).await?;
            }
            transaction
                .commit()
                .await
                .map_err(failed("search import progress write"))?;
            if advanced {
                dead_letter::counted(dead);
            }
            Ok(advanced)
        })
    }

    fn previous_index<'a>(
        &'a self,
        target: &'a str,
    ) -> SyncStoreFuture<'a, Result<Option<Option<String>>, SearchError>> {
        Box::pin(async move { progress::previous(&*self.db, &self.tables, target).await })
    }

    fn record_previous_index<'a>(
        &'a self,
        target: &'a str,
        previous: Option<&'a str>,
    ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
        Box::pin(async move {
            progress::record_previous(&*self.db, &self.tables, target, previous).await
        })
    }

    fn abandon_rebuild<'a>(
        &'a self,
        target: &'a str,
    ) -> SyncStoreFuture<'a, Result<bool, SearchError>> {
        Box::pin(async move { progress::abandon(&*self.db, &self.tables, target).await })
    }

    fn transition_progress<'a>(
        &'a self,
        target: &'a str,
        from: &'a str,
        to: &'a str,
    ) -> SyncStoreFuture<'a, Result<bool, SearchError>> {
        Box::pin(
            async move { progress::transition(&*self.db, &self.tables, target, from, to).await },
        )
    }

    fn progress_stage<'a>(
        &'a self,
        target: &'a str,
    ) -> SyncStoreFuture<'a, Result<Option<String>, SearchError>> {
        Box::pin(async move { progress::stage(&*self.db, &self.tables, target).await })
    }
}
