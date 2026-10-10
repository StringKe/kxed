use crate::article::Article;
use kxed::plugin::{Plugin, PluginDeclaration, PluginResult, PluginRun};
use kxed::plugins::search::sync::ImportOptions;
use kxed::plugins::search::{Search, SearchBackend, SearchPlugin};

/// 建索引；内存引擎的索引随进程消失，每次启动从业务表全量导入一次。业务表由 `SeaOrmPlugin::migrate` 先建好。
pub(crate) struct CatalogPlugin;

impl Plugin for CatalogPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<SearchPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let search = ctx.require_state::<Search>()?;
        search.prepare::<Article>().await?;
        if matches!(search.engine(), SearchBackend::Memory(_)) {
            search.import::<Article>(ImportOptions::default()).await?;
        }
        Ok(())
    }
}
