use super::dead_letter::{self, DeadLetter, DeadLetterReplay, MAX_REPLAY_ROWS};
use super::import::{self, ImportOptions, ImportReport};
use super::store::{SearchSyncStore, SqlSearchSyncStore};
use super::tables::SearchSyncTables;
use super::{outbox, status, SyncStatus};
use crate::seaorm::AsConnection;
use crate::search::{IndexWriter, Search, SearchError, Searchable};
use std::sync::Arc;

impl<E: IndexWriter> Search<E> {
    /// 在调用方的事务里登记一次变更，必须写在业务行之后：业务行的行锁让同一 key 的序号按提交顺序分配。
    /// relay 事后回读当前业务行，所以这里只记录 key，不记录内容。
    pub async fn record_change(
        &self,
        db: &impl AsConnection,
        index: &str,
        key: &str,
    ) -> Result<(), SearchError> {
        outbox::record(
            db.as_connection(),
            &SearchSyncTables::default(),
            &[(index.to_owned(), key.to_owned())],
        )
        .await?;
        self.notify_relay();
        Ok(())
    }

    pub async fn record_changes<I, K>(
        &self,
        db: &impl AsConnection,
        index: &str,
        keys: I,
    ) -> Result<(), SearchError>
    where
        I: IntoIterator<Item = K>,
        K: AsRef<str>,
    {
        let changes: Vec<(String, String)> = keys
            .into_iter()
            .map(|key| (index.to_owned(), key.as_ref().to_owned()))
            .collect();
        outbox::record(db.as_connection(), &SearchSyncTables::default(), &changes).await?;
        if !changes.is_empty() {
            self.notify_relay();
        }
        Ok(())
    }

    /// `record_change` 的类型化写法，索引名与 key 取自 `Searchable`。
    pub async fn record<M: Searchable>(
        &self,
        db: &impl AsConnection,
        model: &M::Model,
    ) -> Result<(), SearchError> {
        let key = M::key(model);
        self.record_change(db, M::INDEX, &key).await
    }

    pub async fn sync_status(&self, index: &str) -> Result<SyncStatus, SearchError> {
        status::status(&**self.database(), &SearchSyncTables::default(), index).await
    }

    /// 按 id 升序列出 `index` 里 id 大于 `after` 的 dead letter，至多 `limit` 条；下一页把上一页最后一条的 id 传回 `after`。
    pub async fn dead_letters(
        &self,
        index: &str,
        after: Option<u64>,
        limit: u64,
    ) -> Result<Vec<DeadLetter>, SearchError> {
        dead_letter::list(
            &**self.database(),
            &SearchSyncTables::default(),
            index,
            after,
            limit,
        )
        .await
    }

    /// 把 `index` 里 id 大于 `after` 的 dead letter 以新序号放回 outbox，一次调用至多 `limit` 条（上限 [`MAX_REPLAY_ROWS`]）。
    /// 结果的 `next` 非空时后面还有，传回 `after` 继续；中途的存储错误在结果的 `error` 里，此前已重放的部分照常计数。
    pub async fn replay_dead_letters(
        &self,
        index: &str,
        after: Option<u64>,
        limit: u64,
    ) -> DeadLetterReplay {
        let limit = limit.clamp(1, MAX_REPLAY_ROWS);
        let replay = dead_letter::replay(
            self.database(),
            &SearchSyncTables::default(),
            index,
            after,
            limit,
        )
        .await;
        if replay.replayed > 0 {
            self.notify_relay();
        }
        replay
    }

    /// 按 id 把 `index` 里的 dead letter 以新序号放回 outbox，不存在或属于别的索引的 id 跳过；结果的 `next` 总是空。
    pub async fn replay_dead_letters_by_id(&self, index: &str, ids: &[u64]) -> DeadLetterReplay {
        let replay =
            dead_letter::replay_ids(self.database(), &SearchSyncTables::default(), index, ids)
                .await;
        if replay.replayed > 0 {
            self.notify_relay();
        }
        replay
    }

    /// 按主键 keyset 分页全量导入，版本号高于导入开始前的全部 outbox 序号；进度逐页落库，中断后再次调用从断点继续。每页的写入与断点在独立 task 里完成，因此接收 `Arc`。
    pub async fn import<M: Searchable + 'static>(
        self: &Arc<Self>,
        options: ImportOptions,
    ) -> Result<ImportReport, SearchError> {
        let store: Arc<dyn SearchSyncStore> = Arc::new(SqlSearchSyncStore::with_default_tables(
            self.database().clone(),
        ));
        import::run::<E, M>(self, &store, options, true, None).await
    }
}
