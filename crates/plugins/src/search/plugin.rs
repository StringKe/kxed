use crate::seaorm::sea_orm::{Database, DatabaseConnection};
use crate::seaorm::{close_budget, DatabaseCapability, SeaOrmPlugin};
use crate::search::sync::{
    SearchSyncStore, SearchSyncTables, SqlSearchSyncStore, SyncRegistry, SyncRelay,
};
use crate::search::{ConfiguredSearchEngine, SearchConfig, SearchError};
use crate::search::{
    DatabaseEngine, IndexSchema, IndexWriter, MemoryEngine, Search, SearchEngineKind,
};
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStop,
    ProcessLocalProbe,
};
use kxed_core::{ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::time::timeout;

/// relay 收尾进行中的一轮只取退出窗口的一段，并为交还租约留出余量，剩余期限留给其后的 plugin。
const ROUND_FRACTION: f32 = 0.25;
const ROUND_FLOOR: Duration = Duration::from_millis(500);
const SURRENDER_FRACTION: f32 = 0.1;
const SURRENDER_FLOOR: Duration = Duration::from_millis(250);

pub struct SearchCapability;

impl PluginCapability for SearchCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("SearchPlugin::new()", "search"),
    );
}

/// 在 SeaORM 连接之上提供 `Search` 句柄。外部引擎或分析库不可达不影响 readiness，对应调用返回 `SearchError::Unavailable`。
#[derive(Default)]
pub struct SearchPlugin {
    analytics: Option<Arc<DatabaseConnection>>,
    registry: Option<Arc<SyncRegistry>>,
    relay: Option<Arc<SyncRelay>>,
    sync_store: Option<Arc<dyn SearchSyncStore>>,
    sync_tables: Option<SearchSyncTables>,
    sync_tables_error: Option<String>,
}

impl SearchPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// relay 据此把 outbox 里的索引名映射到实体；`search.sync.enabled` 为 true 时必需。
    pub fn with_sync(mut self, registry: SyncRegistry) -> Self {
        self.registry = Some(Arc::new(registry));
        self
    }

    /// 注入自定义同步存储实现，替代默认 SQL `SqlSearchSyncStore`。
    #[must_use]
    pub fn with_sync_store(mut self, store: Arc<dyn SearchSyncStore>) -> Self {
        self.sync_store = Some(store);
        self
    }

    /// 为默认 SQL 同步表指定统一前缀（如 `"app"` 或 `"app_"` -> `app_search_outbox` / `app_search_dead_letter` / `app_search_import_progress`）。
    #[must_use]
    pub fn with_sync_table_prefix(mut self, prefix: impl AsRef<str>) -> Self {
        match SearchSyncTables::with_prefix(prefix.as_ref()) {
            Ok(tables) => {
                self.sync_tables = Some(tables);
                self.sync_tables_error = None;
            }
            Err(error) => {
                self.sync_tables_error = Some(error.to_string());
            }
        }
        self
    }

    /// 显式覆写默认 SQL 同步三张表名配置。
    #[must_use]
    pub fn with_sync_tables(mut self, tables: SearchSyncTables) -> Self {
        match tables.validate() {
            Ok(()) => {
                self.sync_tables = Some(tables);
                self.sync_tables_error = None;
            }
            Err(error) => {
                self.sync_tables_error = Some(error.to_string());
            }
        }
        self
    }
}

impl Plugin for SearchPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies
            .require::<SeaOrmPlugin>()
            .provide_capability::<SearchCapability>();
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        Ok(match probe.config::<SearchConfig>()?.engine {
            SearchEngineKind::Memory => vec![ProcessLocalUse::new(
                ProcessLocalSurface::Search,
                "search.engine = memory keeps a process-local index and cannot serve a cluster; switch to search.engine = database or an external engine, or set fabric.allow_process_local = [\"search\"] if a per-process index is intended",
            )],
            _ => Vec::new(),
        })
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        if let Some(error) = &self.sync_tables_error {
            return Err(PluginError::config(error.clone()));
        }
        if probe.config::<SearchConfig>()?.sync.enabled && self.registry.is_none() {
            return Err(PluginError::message(
                "search.sync.enabled requires SearchPlugin::with_sync(registry)",
            ));
        }
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        if let Some(error) = &self.sync_tables_error {
            return Err(PluginError::config(error.clone()));
        }
        let config = ctx.config::<SearchConfig>()?;
        let db = ctx.require_state::<DatabaseConnection>()?;
        let registry = self.registry.clone().filter(|_| config.sync.enabled);
        let backend = match config.engine {
            SearchEngineKind::Memory => {
                let topology = ctx.require_state::<ProcessTopology>()?;
                if !topology.acknowledges_process_local(ProcessLocalSurface::Search) {
                    topology.when_clustered(warn_memory_in_cluster);
                }
                ConfiguredSearchEngine::Memory(MemoryEngine::new())
            }
            SearchEngineKind::Database => {
                let dialect = ctx.require_state::<DatabaseCapability>()?.dialect();
                let mut engine = DatabaseEngine::new(db.clone(), dialect)
                    .with_text_search_config(config.postgres_text_search_config.clone());
                if let Some(options) = config.analytics_connect_options() {
                    let analytics = Database::connect(options).await.map_err(|_| {
                        tracing::warn!("search analytics connection setup failed");
                        PluginError::message("search analytics connection setup failed")
                    })?;
                    let analytics = Arc::new(analytics);
                    self.analytics = Some(analytics.clone());
                    engine = engine.with_analytics_connection(analytics);
                }
                ConfiguredSearchEngine::Database(engine)
            }
            #[cfg(feature = "search-elasticsearch")]
            SearchEngineKind::Elasticsearch => {
                let section = &config.elasticsearch;
                ConfiguredSearchEngine::Elasticsearch(
                    crate::search::ElasticsearchEngine::new(section.url(), section.options())
                        .map_err(engine_error)?,
                )
            }
            #[cfg(feature = "search-opensearch")]
            SearchEngineKind::OpenSearch => {
                let section = &config.opensearch;
                ConfiguredSearchEngine::OpenSearch(
                    crate::search::OpenSearchEngine::new(section.url(), section.options())
                        .map_err(engine_error)?,
                )
            }
            #[cfg(feature = "analytics-clickhouse")]
            SearchEngineKind::ClickHouse => ConfiguredSearchEngine::ClickHouse(
                config.clickhouse.engine().map_err(engine_error)?,
            ),
            #[cfg(feature = "search-meilisearch")]
            SearchEngineKind::Meilisearch => ConfiguredSearchEngine::Meilisearch(
                config.meilisearch.engine().map_err(engine_error)?,
            ),
            #[cfg(feature = "search-typesense")]
            SearchEngineKind::Typesense => {
                ConfiguredSearchEngine::Typesense(config.typesense.engine().map_err(engine_error)?)
            }
        };
        let unprepared = match &self.registry {
            Some(registry) => prepare_indexes(&backend, registry).await?,
            None => Vec::new(),
        };
        #[cfg(feature = "analytics-lake")]
        if let Some(lake) = config.lake.engine().map_err(engine_error)? {
            ctx.provide(Search::new(lake, db.clone()).with_limits(config.limits()))?;
        }
        let search = ctx.provide(
            Search::new(backend, db.clone())
                .with_limits(config.limits())
                .with_sync_settings(config.sync.settings())
                .with_unprepared(unprepared),
        )?;
        if let Some(registry) = registry {
            let store: Arc<dyn SearchSyncStore> = if let Some(custom) = self.sync_store.clone() {
                custom
            } else {
                let tables = self.sync_tables.clone().unwrap_or_default();
                Arc::new(
                    SqlSearchSyncStore::new(db.clone(), tables)
                        .map_err(|error| PluginError::config(error.to_string()))?,
                )
            };
            store.migrate().await.map_err(|error| {
                PluginError::message(format!("search sync migration failed: {error}"))
            })?;
            let relay = ctx.provide(SyncRelay::with_store(search, registry, store))?;
            // 命令进程只为 `search` 命令提供句柄，后台 relay 归服务进程，`search relay run` 手动推进一轮。
            if !CommandProcess::is_active(&ctx.app_state()) {
                ctx.spawn("search-sync-relay", relay.clone().run(ctx.stop_token()))?;
                self.relay = Some(relay);
            }
        }
        Ok(())
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        if let Some(relay) = self.relay.take() {
            let reserve = ctx.slice(SURRENDER_FRACTION, SURRENDER_FLOOR);
            let round = ctx.slice(ROUND_FRACTION, ROUND_FLOOR);
            let remaining = ctx.remaining();
            let grace = round.min(remaining.saturating_sub(reserve));
            let now = Instant::now();
            relay.stop_by(now + grace, now + (grace + reserve).min(remaining));
        }
        Ok(())
    }

    async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
        let Some(analytics) = self.analytics.take() else {
            return Ok(());
        };
        let release = ctx.config::<SearchConfig>()?.analytics_acquire_timeout();
        match timeout(close_budget(&ctx, release), analytics.close_by_ref()).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(PluginError::message(
                "search analytics connection close failed",
            )),
            Err(_) => Err(PluginError::message(
                "search analytics connection close timed out",
            )),
        }
    }
}

/// `with_sync` 登记的实体在启动时建好索引。引擎暂时不可达不影响 readiness，返回没建成的索引，由 `Search` 在首次读写前补建；mapping 冲突等其他错误让启动失败，不带着与 schema 不符的索引运行。
async fn prepare_indexes(
    backend: &ConfiguredSearchEngine,
    registry: &SyncRegistry,
) -> PluginResult<Vec<IndexSchema>> {
    let mut unprepared = Vec::new();
    for schema in registry.schemas() {
        match backend.ensure_index(schema).await {
            Ok(()) => {}
            Err(SearchError::Unavailable) => {
                tracing::warn!(
                    index = schema.index(),
                    "search engine unavailable at startup; the index is created before its first use"
                );
                unprepared.push(schema.clone());
            }
            Err(error) => {
                return Err(PluginError::message(format!(
                    "search index {} setup failed: {error}",
                    schema.index()
                )))
            }
        }
    }
    Ok(unprepared)
}

/// 引擎构造不发请求：参数解析失败是配置错误，HTTP client 建不起来（TLS 后端初始化一类）与配置无关，不标。
/// `SearchError` 的消息不含 URL 与凭据。
#[cfg(any(
    feature = "search-elasticsearch",
    feature = "search-opensearch",
    feature = "analytics-clickhouse",
    feature = "search-meilisearch",
    feature = "search-typesense",
    feature = "analytics-lake"
))]
fn engine_error(error: crate::search::SearchError) -> PluginError {
    let reason = format!("search engine setup failed: {error}");
    match error {
        SearchError::InvalidRequest(_) => PluginError::config(reason),
        _ => PluginError::message(reason),
    }
}

fn warn_memory_in_cluster() {
    tracing::warn!(
        "search: this process joined a cluster but `search.engine = memory` keeps a \
         process-local index; other processes neither see its documents nor receive its \
         writes. Switch to `search.engine = database` or an external engine, or set \
         `fabric.allow_process_local = [\"search\"]` to record that a per-process index \
         is intended."
    );
}

#[cfg(test)]
mod tests {
    use crate::seaorm::sea_orm::{ConnectionTrait, Database, DbBackend, Statement};
    use crate::search::SearchConfig;
    use kxed_core::testing::EVENT_LIMIT;
    use kxed_core::ConfigLoader;
    use std::time::Duration;

    /// 被撤销的查询让 SQLite worker 继续执行，SQLx 自带的归还 ping 排在它后面；归还检查在 acquire 期限处放弃这条连接，池名额让给新连接，而不是等慢查询结束。
    #[tokio::test]
    async fn a_cancelled_analytics_query_releases_its_pool_slot_within_the_bound() {
        let config = ConfigLoader::testing()
            .with_override("search.analytics.url", "sqlite::memory:")
            .unwrap()
            .with_override("search.analytics.max_connections", 1)
            .unwrap()
            .with_override("search.analytics.acquire_timeout", "300ms")
            .unwrap()
            .load()
            .unwrap()
            .config::<SearchConfig>()
            .unwrap();
        let analytics = Database::connect(config.analytics_connect_options().unwrap())
            .await
            .unwrap();
        let statement = |sql: &str| Statement::from_string(DbBackend::Sqlite, sql);
        analytics
            .query_one_raw(statement("SELECT 1"))
            .await
            .unwrap();
        let slow = statement(
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 50000000) SELECT COUNT(*) FROM n",
        );
        let cancel_after = Duration::from_millis(100);
        let cancelled = tokio::time::timeout(cancel_after, analytics.query_one_raw(slow)).await;
        assert!(cancelled.is_err(), "the slow query must still be running");
        // 慢查询结束后归还检查会通过、连接回到空闲队列；池里一条连接都不剩只能是归还检查到期硬关闭。
        let pool = analytics.get_sqlite_connection_pool();
        tokio::time::timeout(EVENT_LIMIT, async {
            while pool.size() > 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the release check must give up on the connection held by the cancelled query");
        analytics
            .query_one_raw(statement("SELECT 1"))
            .await
            .expect("the pool slot held by the cancelled query must be released");
    }
}
