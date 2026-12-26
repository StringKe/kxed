#[cfg(feature = "analytics")]
use crate::analytics::{
    AnalyticsEngine, AnalyticsQuery, AnalyticsRows, DEFAULT_ANALYTICS_ROWS, MAX_ANALYTICS_ROWS,
    RawQuery,
};
use crate::outbox::OutboxWakeup;
use crate::seaorm::sea_orm::{DatabaseConnection, EntityTrait};
use crate::search::sync::{SearchSyncStore, SqlSearchSyncStore, SyncSettings};
use crate::search::unprepared::Unprepared;
use crate::search::{
    ConfiguredSearchEngine, DEFAULT_LIMIT, Engine, EngineCapabilities, IndexSchema, IndexWriter,
    MAX_LIMIT, OperationOutcome, SearchEngine, SearchError, SearchHits, SearchRequest, Searchable,
    Total, hydrate,
};
use std::sync::Arc;
use std::time::Duration;

/// 请求未给 limit 时的默认值与允许的上限，来自 `search` 配置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchLimits {
    pub default_limit: u32,
    pub max_limit: u32,
    pub max_rows: u32,
}

impl Default for SearchLimits {
    fn default() -> Self {
        Self {
            default_limit: DEFAULT_LIMIT,
            max_limit: MAX_LIMIT,
            max_rows: 10_000,
        }
    }
}

/// 检索并回表后的一页业务行。
pub struct SearchPage<M: EntityTrait> {
    pub models: Vec<M::Model>,
    pub total: Total,
    pub took: Duration,
    pub stale: u64,
}

/// 业务代码使用的入口。可用的方法由引擎实现的能力 trait 决定：只读引擎没有 `sync`，只实现检索的引擎没有 `analyze`，这些限制在编译期生效。
pub struct Search<E = ConfiguredSearchEngine> {
    engine: E,
    db: Arc<DatabaseConnection>,
    limits: SearchLimits,
    sync: SyncSettings,
    sync_store: Arc<dyn SearchSyncStore>,
    unprepared: Option<Unprepared<E>>,
    wakeup: OutboxWakeup,
}

impl<E: Engine> Search<E> {
    pub fn new(engine: E, db: Arc<DatabaseConnection>) -> Self {
        let sync_store: Arc<dyn SearchSyncStore> =
            Arc::new(SqlSearchSyncStore::with_default_tables(db.clone()));
        Self {
            engine,
            db,
            limits: SearchLimits::default(),
            sync: SyncSettings::default(),
            sync_store,
            unprepared: None,
            wakeup: OutboxWakeup::local(),
        }
    }

    /// 绑定检索同步存储（与 [`crate::search::sync::SyncRelay`] 共享同一存储及表前缀配置）。
    pub fn with_sync_store(mut self, store: Arc<dyn SearchSyncStore>) -> Self {
        self.sync_store = store;
        self
    }

    /// 返回当前绑定的检索同步存储引用。
    pub fn sync_store(&self) -> &Arc<dyn SearchSyncStore> {
        &self.sync_store
    }

    pub(crate) fn with_wakeup(mut self, wakeup: OutboxWakeup) -> Self {
        self.wakeup = wakeup;
        self
    }

    /// 手动唤醒后台搜索同步 Relay（通常在外部事务提交后调用以消除跨进程轮询延迟）。
    pub fn notify_relay(&self) {
        self.wakeup.trigger();
    }

    pub(crate) fn wakeup(&self) -> &OutboxWakeup {
        &self.wakeup
    }

    pub(crate) async fn woken(&self) {
        self.wakeup.notified().await;
    }

    /// 首次读写 `index` 前补建启动时没建成的索引。
    async fn ready(&self, index: &str) -> Result<(), SearchError> {
        match &self.unprepared {
            Some(unprepared) => unprepared.prepare(&self.engine, index).await,
            None => Ok(()),
        }
    }

    /// 其他路径（`prepare`、relay）已建好 `index` 时撤下补建记录。
    pub(crate) fn mark_prepared(&self, index: &str) {
        if let Some(unprepared) = &self.unprepared {
            unprepared.forget(index);
        }
    }

    pub fn with_sync_settings(mut self, settings: SyncSettings) -> Self {
        self.sync = settings;
        self
    }

    pub fn sync_settings(&self) -> &SyncSettings {
        &self.sync
    }

    pub(crate) fn database(&self) -> &Arc<DatabaseConnection> {
        &self.db
    }

    pub fn with_limits(mut self, limits: SearchLimits) -> Self {
        self.limits = limits;
        self
    }

    pub fn engine(&self) -> &E {
        &self.engine
    }

    pub fn capabilities(&self) -> EngineCapabilities {
        self.engine.capabilities()
    }

    pub fn limits(&self) -> SearchLimits {
        self.limits
    }
}

impl<E: SearchEngine> Search<E> {
    /// 只取引擎给出的有序 key，不回表。
    pub async fn keys<M: Searchable>(
        &self,
        request: SearchRequest,
    ) -> Result<SearchHits, SearchError> {
        let request = request.with_default_limit(self.limits.default_limit);
        let schema = M::schema();
        request.validate(&schema, self.limits.max_limit)?;
        self.ready(schema.index()).await?;
        self.engine.search(&schema, &request).await
    }

    pub async fn search<M: Searchable>(
        &self,
        request: SearchRequest,
    ) -> Result<SearchPage<M>, SearchError> {
        let scope = request.scope().clone();
        let hits = self.keys::<M>(request).await?;
        let hydrated = hydrate::<M>(&*self.db, &hits.keys, &scope).await?;
        Ok(SearchPage {
            models: hydrated.models,
            total: hits.total,
            took: hits.took,
            stale: hydrated.stale,
        })
    }
}

#[cfg(feature = "analytics")]
#[cfg_attr(docsrs, doc(cfg(feature = "analytics")))]
impl<E: AnalyticsEngine> Search<E> {
    pub async fn analyze(&self, query: AnalyticsQuery) -> Result<AnalyticsRows, SearchError> {
        let query = query.with_default_limit(self.limits.max_rows.min(DEFAULT_ANALYTICS_ROWS));
        query.validate(self.limits.max_rows)?;
        self.engine.analyze(&query).await
    }

    /// 只对 `capabilities().raw_sql` 为 true 的引擎开放；租户条件由调用方写进 SQL。
    pub async fn raw(&self, query: RawQuery) -> Result<AnalyticsRows, SearchError> {
        if !self.engine.capabilities().raw_sql {
            return Err(SearchError::unsupported("raw SQL"));
        }
        let query = query.with_default_limit(self.limits.max_rows.min(DEFAULT_ANALYTICS_ROWS));
        if query.row_limit() > self.limits.max_rows.min(MAX_ANALYTICS_ROWS) {
            return Err(SearchError::invalid(format!(
                "raw limit must not exceed {}",
                self.limits.max_rows
            )));
        }
        self.engine.raw(&query).await
    }
}

impl<E: IndexWriter> Search<E> {
    /// `unprepared` 是启动时引擎不可达、没建成的索引，由首次读写补建。
    pub(crate) fn with_unprepared(mut self, unprepared: Vec<IndexSchema>) -> Self {
        self.unprepared = (!unprepared.is_empty()).then(|| Unprepared::new(unprepared));
        self
    }

    pub async fn prepare<M: Searchable>(&self) -> Result<(), SearchError> {
        let schema = M::schema();
        self.engine.ensure_index(&schema).await?;
        self.mark_prepared(schema.index());
        Ok(())
    }

    /// `document` 返回 `None` 时删除。`version` 取自行的单调序号，例如 `updated_at` 的微秒数。
    pub async fn sync<M: Searchable>(
        &self,
        model: &M::Model,
        version: u64,
    ) -> Result<OperationOutcome, SearchError> {
        self.ready(M::INDEX).await?;
        let key = M::key(model);
        match M::document(model) {
            Some(document) => {
                let document = serde_json::to_value(document).map_err(|_| {
                    SearchError::invalid(format!("document for {} is not serializable", M::INDEX))
                })?;
                self.engine.upsert(M::INDEX, &key, version, document).await
            }
            None => self.engine.delete(M::INDEX, &key, version).await,
        }
    }

    pub async fn remove<M: Searchable>(
        &self,
        key: &str,
        version: u64,
    ) -> Result<OperationOutcome, SearchError> {
        self.ready(M::INDEX).await?;
        self.engine.delete(M::INDEX, key, version).await
    }

    pub async fn flush<M: Searchable>(&self) -> Result<(), SearchError> {
        self.ready(M::INDEX).await?;
        self.engine.flush(M::INDEX).await
    }
}
