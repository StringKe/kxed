use crate::{DatabaseEngine, EngineKind, MemoryEngine, Search, SearchBackend, SearchConfig};
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDependencies, PluginError, PluginFuture, PluginShutdown,
    PluginStart,
};
use kxed_core::ProcessTopology;
use kxed_plugin_seaorm::sea_orm::{Database, DatabaseConnection};
use kxed_plugin_seaorm::{DatabaseCapability, SeaOrmPlugin};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;

/// 关闭分析连接池只取退出窗口的一小段，剩余期限留给其后的 plugin。
const CLOSE_FRACTION: f32 = 0.1;
const CLOSE_FLOOR: Duration = Duration::from_millis(250);

pub struct SearchCapability;

impl PluginCapability for SearchCapability {}

/// 在 SeaORM 连接之上提供 `Search` 句柄。外部引擎或分析库不可达不影响 readiness，
/// 对应调用返回 `SearchError::Unavailable`。
#[derive(Default)]
pub struct SearchPlugin {
    analytics: Option<Arc<DatabaseConnection>>,
}

impl SearchPlugin {
    pub fn new() -> Self {
        Self::default()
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
            let db = ctx.state::<DatabaseConnection>()?;
            let backend = match config.engine {
                EngineKind::Memory => {
                    let topology = ctx.state::<ProcessTopology>()?;
                    if topology.is_clustered() {
                        return Err(PluginError::message(
                            "search.engine = memory keeps a process-local index and cannot serve a cluster",
                        ));
                    }
                    topology.when_clustered(warn_memory_in_cluster);
                    SearchBackend::Memory(MemoryEngine::new())
                }
                EngineKind::Database => {
                    let dialect = ctx.state::<DatabaseCapability>()?.dialect();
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
            };
            ctx.provide(Search::new(backend, db).with_limits(config.limits()))?;
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            let Some(analytics) = self.analytics.take() else {
                return Ok(());
            };
            let budget = ctx.slice(CLOSE_FRACTION, CLOSE_FLOOR);
            match timeout(budget, analytics.close_by_ref()).await {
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

fn warn_memory_in_cluster() {
    tracing::warn!(
        "search: this process joined a cluster but `search.engine = memory` keeps a \
         process-local index; other processes neither see its documents nor receive its \
         writes. Switch to `search.engine = database` or an external engine."
    );
}
