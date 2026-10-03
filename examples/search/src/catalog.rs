use crate::article::{ensure_table, Article};
use kxed::plugin::{Plugin, PluginDependencies, PluginError, PluginFuture, PluginStart};
use kxed::plugins::seaorm::sea_orm::DatabaseConnection;
use kxed::plugins::search::sync::ImportOptions;
use kxed::plugins::search::{Search, SearchBackend, SearchPlugin};

/// 建业务表；内存引擎的索引随进程消失，每次启动从业务表全量导入一次。
pub(crate) struct CatalogPlugin;

impl Plugin for CatalogPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<SearchPlugin>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let db = ctx.require_state::<DatabaseConnection>()?;
            ensure_table(&*db).await.map_err(|error| {
                PluginError::message(format!("articles table setup failed: {error}"))
            })?;
            let search = ctx.require_state::<Search>()?;
            search.prepare::<Article>().await.map_err(search_error)?;
            if matches!(search.engine(), SearchBackend::Memory(_)) {
                search
                    .import::<Article>(ImportOptions::default())
                    .await
                    .map_err(search_error)?;
            }
            Ok(())
        })
    }
}

fn search_error(error: kxed::plugins::search::SearchError) -> PluginError {
    PluginError::message(format!("articles index setup failed: {error}"))
}
