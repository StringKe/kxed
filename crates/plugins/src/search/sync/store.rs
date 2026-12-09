//! 检索同步存储抽象 [`SearchSyncStore`] 与默认 SeaORM 实现 [`SqlSearchSyncStore`]。

use super::dead_letter::{self, DeadLetter, DeadLetterEntry, DeadLetterReplay};
use super::outbox::{self, ClaimedChange};
use super::progress::{self, ImportProgress, SyncFence};
use super::schema;
use super::sql::{begin, failed};
use super::status::{self, OutboxBacklog, SyncStatus};
use super::tables::SearchSyncTables;
use crate::seaorm::sea_orm::{DatabaseConnection, DatabaseTransaction};
use crate::search::SearchError;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// 异步检索同步存储返回 Future 类型别名。
pub type SyncStoreFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 检索同步（outbox / dead letter / import progress）底层存储抽象。
pub trait SearchSyncStore: Send + Sync {
    /// 初始化或校验同步所需的存储结构（SQL 实现执行建表迁移）。
    fn migrate(&self) -> SyncStoreFuture<'_, Result<(), SearchError>>;

    /// 记录一批待同步的 `(index, key)` 变更。
    fn record_changes<'a>(
        &'a self,
        changes: &'a [(String, String)],
    ) -> SyncStoreFuture<'a, Result<(), SearchError>>;

    /// 在调用方的数据库事务内记录一批待同步变更。
    fn record_changes_in_tx<'a>(
        &'a self,
        txn: &'a DatabaseTransaction,
        changes: &'a [(String, String)],
    ) -> SyncStoreFuture<'a, Result<(), SearchError>>;

    /// 租约领取一批到期的 outbox 变更行。
    fn claim<'a>(
        &'a self,
        token: &'a str,
        now_ms: i64,
        lease_until_ms: i64,
        limit: u32,
    ) -> SyncStoreFuture<'a, Result<Vec<ClaimedChange>, SearchError>>;

    /// 删除仍由 `token` 持有的已完成 outbox 行，返回实际删除行数。
    fn delete_claimed<'a>(
        &'a self,
        token: &'a str,
        ids: &'a [i64],
    ) -> SyncStoreFuture<'a, Result<u64, SearchError>>;

    /// 释放租约并按 `retry_at_ms` 退避；`refund` 为 true 时退还本次 attempts 计数。
    fn release_claimed<'a>(
        &'a self,
        token: &'a str,
        ids: &'a [i64],
        retry_at_ms: i64,
        error: &'a str,
        refund: bool,
    ) -> SyncStoreFuture<'a, Result<(), SearchError>>;

    /// 交还指定令牌仍持有的行（排除 `kept`）并退还 attempts。
    fn surrender<'a>(
        &'a self,
        tokens: &'a [String],
        kept: &'a [i64],
        now_ms: i64,
    ) -> SyncStoreFuture<'a, Result<(), SearchError>>;

    /// 为不高于导入栅栏的变更换发新序号并移除旧记录。
    fn reissue<'a>(
        &'a self,
        token: &'a str,
        index: &'a str,
        keys: &'a [String],
        ids: &'a [i64],
    ) -> SyncStoreFuture<'a, Result<(), SearchError>>;

    /// 查询 `index` 上序号不超过 `seq` 的未完成变更数。
    fn pending_upto<'a>(
        &'a self,
        index: &'a str,
        seq: i64,
    ) -> SyncStoreFuture<'a, Result<u64, SearchError>>;

    /// 将仍由 `token` 持有的 outbox 行原子移入 dead letter。
    fn move_claimed_to_dead_letter<'a>(
        &'a self,
        token: &'a str,
        dead: Vec<(DeadLetterEntry, Vec<i64>)>,
    ) -> SyncStoreFuture<'a, Result<(), SearchError>>;

    /// 列出 `index` 下 id 大于 `after` 的 dead letter。
    fn list_dead_letters<'a>(
        &'a self,
        index: &'a str,
        after: Option<u64>,
        limit: u64,
    ) -> SyncStoreFuture<'a, Result<Vec<DeadLetter>, SearchError>>;

    /// 按游标重放 dead letter 回到 outbox。
    fn replay_dead_letters<'a>(
        &'a self,
        index: &'a str,
        after: Option<u64>,
        max_rows: u64,
    ) -> SyncStoreFuture<'a, DeadLetterReplay>;

    /// 按 id 重放 dead letter 回到 outbox。
    fn replay_dead_letters_by_id<'a>(
        &'a self,
        index: &'a str,
        ids: &'a [u64],
    ) -> SyncStoreFuture<'a, DeadLetterReplay>;

    /// 查询指定索引的同步积压、死信数与最近导入进度。
    fn sync_status<'a>(&'a self, index: &'a str)
        -> SyncStoreFuture<'a, Result<SyncStatus, SearchError>>;

    /// 查询所有索引的 outbox 积压统计（用于定时刷新指标）。
    fn outbox_backlogs(
        &self,
    ) -> SyncStoreFuture<'_, Result<HashMap<String, OutboxBacklog>, SearchError>>;

    /// 查询所有索引的导入栅栏与进行中重建双写目标。
    fn fences(&self) -> SyncStoreFuture<'_, Result<HashMap<String, SyncFence>, SearchError>>;

    /// 分配一个高于此前 outbox 行的单调序号。
    fn allocate_seq(&self) -> SyncStoreFuture<'_, Result<i64, SearchError>>;

    /// 启动新导入并写入 `PREPARING` 初始进度。
    fn start_import<'a>(
        &'a self,
        index: &'a str,
        target: &'a str,
    ) -> SyncStoreFuture<'a, Result<ImportProgress, SearchError>>;

    /// 按物理目标索引名读取导入进度。
    fn load_progress<'a>(
        &'a self,
        target: &'a str,
    ) -> SyncStoreFuture<'a, Result<Option<ImportProgress>, SearchError>>;

    /// 查询指定逻辑索引正在进行的重建进度。
    fn running_rebuild<'a>(
        &'a self,
        index: &'a str,
    ) -> SyncStoreFuture<'a, Result<Option<ImportProgress>, SearchError>>;

    /// 在单个原子操作中推进导入断点、写回过期变更并记录本页死信，返回断点是否成功推进。
    #[allow(clippy::too_many_arguments)]
    fn commit_import_page<'a>(
        &'a self,
        target: &'a str,
        started_seq: u64,
        last_key: &'a str,
        from_rows: u64,
        scanned_rows: u64,
        changed: &'a [(String, String)],
        dead: &'a [DeadLetterEntry],
    ) -> SyncStoreFuture<'a, Result<bool, SearchError>>;

    /// 查询重建切换前持久化的前任索引名。
    fn previous_index<'a>(
        &'a self,
        target: &'a str,
    ) -> SyncStoreFuture<'a, Result<Option<Option<String>>, SearchError>>;

    /// 首次切换前持久化前任索引名。
    fn record_previous_index<'a>(
        &'a self,
        target: &'a str,
        previous: Option<&'a str>,
    ) -> SyncStoreFuture<'a, Result<(), SearchError>>;

    /// 将进行中的重建标记为失败，返回是否发生状态变更。
    fn abandon_rebuild<'a>(&'a self, target: &'a str)
        -> SyncStoreFuture<'a, Result<bool, SearchError>>;

    /// 条件状态流转（仅当当前状态为 `from` 时更新为 `to`）。
    fn transition_progress<'a>(
        &'a self,
        target: &'a str,
        from: &'a str,
        to: &'a str,
    ) -> SyncStoreFuture<'a, Result<bool, SearchError>>;

    /// 读取进度行的原始状态字符串。
    fn progress_stage<'a>(
        &'a self,
        target: &'a str,
    ) -> SyncStoreFuture<'a, Result<Option<String>, SearchError>>;
}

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
            outbox::claim(&*self.db, &self.tables, token, now_ms, lease_until_ms, limit).await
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
        Box::pin(async move {
            outbox::surrender(&*self.db, &self.tables, tokens, kept, now_ms).await
        })
    }

    fn reissue<'a>(
        &'a self,
        token: &'a str,
        index: &'a str,
        keys: &'a [String],
        ids: &'a [i64],
    ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
        Box::pin(async move {
            outbox::reissue(&*self.db, &self.tables, token, index, keys, ids).await
        })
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
        Box::pin(async move {
            dead_letter::move_claimed(&self.db, &self.tables, token, dead).await
        })
    }

    fn list_dead_letters<'a>(
        &'a self,
        index: &'a str,
        after: Option<u64>,
        limit: u64,
    ) -> SyncStoreFuture<'a, Result<Vec<DeadLetter>, SearchError>> {
        Box::pin(async move { dead_letter::list(&*self.db, &self.tables, index, after, limit).await })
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
        Box::pin(async move { progress::transition(&*self.db, &self.tables, target, from, to).await })
    }

    fn progress_stage<'a>(
        &'a self,
        target: &'a str,
    ) -> SyncStoreFuture<'a, Result<Option<String>, SearchError>> {
        Box::pin(async move { progress::stage(&*self.db, &self.tables, target).await })
    }
}
