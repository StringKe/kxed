use crate::seaorm::sea_orm::{Database, DatabaseConnection};
use crate::seaorm::{DatabaseCapability, SeaOrmPlugin, close_budget};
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
    pub fn with_table_prefix(mut self, prefix: impl AsRef<str>) -> Self {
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
        #[cfg(feature = "redis")]
        dependencies.after::<crate::redis::RedisPlugin>();
        #[cfg(feature = "seaorm-migration")]
        if self.sync_store.is_none() && self.registry.is_some() && self.sync_tables_error.is_none()
        {
            let tables = self.sync_tables.clone().unwrap_or_default();
            dependencies.publish(crate::seaorm::PluginMigrations::new(
                "search_sync",
                crate::seaorm::PRIORITY_PLUGIN,
                move || crate::search::sync::search_sync_migrations_with_tables(tables.clone()),
            ));
        }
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
        Self::check_type_config(probe)?;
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

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<SearchConfig>()?;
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
        let command = CommandProcess::is_active(&ctx.app_state());
        let unprepared = match &self.registry {
            Some(registry) if !command => prepare_indexes(&backend, registry).await?,
            _ => Vec::new(),
        };
        #[cfg(feature = "analytics-lake")]
        if let Some(lake) = config.lake.engine().map_err(engine_error)? {
            ctx.provide(Search::new(lake, db.clone()).with_limits(config.limits()))?;
        }
        let sync_store: Arc<dyn SearchSyncStore> = if let Some(custom) = self.sync_store.clone() {
            custom
        } else {
            let tables = self.sync_tables.clone().unwrap_or_default();
            Arc::new(
                SqlSearchSyncStore::new(db.clone(), tables)
                    .map_err(|error| PluginError::config(error.to_string()))?,
            )
        };
        let wakeup = crate::outbox::OutboxWakeup::from_plugin_run(&ctx, "search_sync");
        let search = ctx.provide(
            Search::new(backend, db.clone())
                .with_limits(config.limits())
                .with_sync_settings(config.sync.settings())
                .with_sync_store(Arc::clone(&sync_store))
                .with_unprepared(unprepared)
                .with_wakeup(wakeup),
        )?;
        if let Some(registry) = registry {
            // 命令进程不在 start() 中执行建表 DDL，也不启动后台 relay；服务进程先迁移同步存储，再启动后台 relay。
            if !command {
                sync_store.migrate().await.map_err(|error| {
                    PluginError::message(format!("search sync migration failed: {error}"))
                })?;
            }
            let relay = ctx.provide(SyncRelay::with_store(search, registry, sync_store))?;
            if !command {
                ctx.spawn_worker(
                    "search-sync-relay",
                    relay
                        .clone()
                        .run_with_drain(ctx.stop_token(), ctx.background_drain()),
                )?;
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
            Err(_) => {
                tracing::warn!(
                    reason = "timeout",
                    "search analytics connection close timed out; continuing shutdown"
                );
                Ok(())
            }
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
                )));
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
mod tests;
