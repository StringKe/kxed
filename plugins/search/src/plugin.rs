use crate::sync::{self, SyncRegistry, SyncRelay};
use crate::{DatabaseEngine, EngineKind, MemoryEngine, Search, SearchBackend, SearchConfig};
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDependencies, PluginDrain, PluginError, PluginFuture,
    PluginShutdown, PluginStart,
};
use kxed_core::ProcessTopology;
use kxed_plugin_seaorm::sea_orm::{Database, DatabaseConnection};
use kxed_plugin_seaorm::{close_budget, DatabaseCapability, SeaOrmPlugin};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::time::timeout;

/// relay 收尾进行中的一轮只取退出窗口的一段，并为交还租约留出余量，剩余期限留给其后的 plugin。
const ROUND_FRACTION: f32 = 0.25;
const ROUND_FLOOR: Duration = Duration::from_millis(500);
const SURRENDER_FRACTION: f32 = 0.1;
const SURRENDER_FLOOR: Duration = Duration::from_millis(250);

pub struct SearchCapability;

impl PluginCapability for SearchCapability {}

/// 在 SeaORM 连接之上提供 `Search` 句柄。外部引擎或分析库不可达不影响 readiness，
/// 对应调用返回 `SearchError::Unavailable`。
#[derive(Default)]
pub struct SearchPlugin {
    analytics: Option<Arc<DatabaseConnection>>,
    registry: Option<Arc<SyncRegistry>>,
    relay: Option<Arc<SyncRelay>>,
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
}

impl Plugin for SearchPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies
            .require::<SeaOrmPlugin>()
            .provide_capability::<SearchCapability>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let config = ctx.config::<SearchConfig>()?;
            let db = ctx.require_state::<DatabaseConnection>()?;
            let registry = match (config.sync.enabled, self.registry.clone()) {
                (false, _) => None,
                (true, Some(registry)) => Some(registry),
                (true, None) => {
                    return Err(PluginError::message(
                        "search.sync.enabled requires SearchPlugin::with_sync(registry)",
                    ))
                }
            };
            let backend = match config.engine {
                EngineKind::Memory => {
                    let topology = ctx.require_state::<ProcessTopology>()?;
                    if !config.allow_process_local_in_cluster {
                        if topology.is_clustered() {
                            return Err(PluginError::message(
                                "search.engine = memory keeps a process-local index and cannot serve a cluster; set search.allow_process_local_in_cluster = true if a per-process index is intended",
                            ));
                        }
                        topology.when_clustered(warn_memory_in_cluster);
                    }
                    SearchBackend::Memory(MemoryEngine::new())
                }
                EngineKind::Database => {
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
                    SearchBackend::Database(engine)
                }
                #[cfg(feature = "elasticsearch")]
                EngineKind::Elasticsearch => {
                    let section = &config.elasticsearch;
                    SearchBackend::Elasticsearch(
                        crate::ElasticsearchEngine::new(section.url(), section.options())
                            .map_err(engine_error)?,
                    )
                }
                #[cfg(feature = "opensearch")]
                EngineKind::OpenSearch => {
                    let section = &config.opensearch;
                    SearchBackend::OpenSearch(
                        crate::OpenSearchEngine::new(section.url(), section.options())
                            .map_err(engine_error)?,
                    )
                }
                #[cfg(feature = "clickhouse")]
                EngineKind::ClickHouse => {
                    SearchBackend::ClickHouse(config.clickhouse.engine().map_err(engine_error)?)
                }
                #[cfg(feature = "meilisearch")]
                EngineKind::Meilisearch => {
                    SearchBackend::Meilisearch(config.meilisearch.engine().map_err(engine_error)?)
                }
                #[cfg(feature = "typesense")]
                EngineKind::Typesense => {
                    SearchBackend::Typesense(config.typesense.engine().map_err(engine_error)?)
                }
            };
            #[cfg(feature = "lake")]
            if let Some(lake) = config.lake.engine().map_err(engine_error)? {
                ctx.provide(Search::new(lake, db.clone()).with_limits(config.limits()))?;
            }
            let search = ctx.provide(
                Search::new(backend, db.clone())
                    .with_limits(config.limits())
                    .with_sync_settings(config.sync.settings()),
            )?;
            if let Some(registry) = registry {
                sync::migrate(&db).await.map_err(|error| {
                    PluginError::message(format!("search sync migration failed: {error}"))
                })?;
                let relay = ctx.provide(SyncRelay::new(search, registry))?;
                ctx.spawn("search-sync-relay", relay.clone().run(ctx.stop_token()))?;
                self.relay = Some(relay);
            }
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            if let Some(relay) = self.relay.take() {
                let reserve = ctx.slice(SURRENDER_FRACTION, SURRENDER_FLOOR);
                let round = ctx.slice(ROUND_FRACTION, ROUND_FLOOR);
                let remaining = ctx.remaining();
                let grace = round.min(remaining.saturating_sub(reserve));
                let now = Instant::now();
                relay.stop_by(now + grace, now + (grace + reserve).min(remaining));
            }
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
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
        })
    }
}

/// 引擎构造只解析参数；`SearchError` 的消息不含 URL 与凭据。
#[cfg(any(
    feature = "elasticsearch",
    feature = "opensearch",
    feature = "clickhouse",
    feature = "meilisearch",
    feature = "typesense",
    feature = "lake"
))]
fn engine_error(error: crate::SearchError) -> PluginError {
    PluginError::message(format!("search engine setup failed: {error}"))
}

fn warn_memory_in_cluster() {
    tracing::warn!(
        "search: this process joined a cluster but `search.engine = memory` keeps a \
         process-local index; other processes neither see its documents nor receive its \
         writes. Switch to `search.engine = database` or an external engine, or set \
         `search.allow_process_local_in_cluster = true` to record that a per-process index \
         is intended."
    );
}

#[cfg(test)]
mod tests {
    use crate::SearchConfig;
    use kxed_core::ConfigLoader;
    use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, Database, DbBackend, Statement};
    use std::time::{Duration, Instant};

    /// 被撤销的查询让 SQLite worker 继续执行，SQLx 自带的归还 ping 排在它后面；
    /// 归还检查在 acquire 期限处放弃这条连接，池名额让给新连接，而不是等慢查询结束。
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
            .section::<SearchConfig>()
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
        let cancelled =
            tokio::time::timeout(Duration::from_millis(100), analytics.query_one_raw(slow)).await;
        assert!(cancelled.is_err(), "the slow query must still be running");
        tokio::time::sleep(Duration::from_millis(600)).await;
        let started = Instant::now();
        analytics
            .query_one_raw(statement("SELECT 1"))
            .await
            .expect("the pool slot held by the cancelled query must be released");
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
    }
}
