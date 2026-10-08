//! 文章写进 SQL 业务表，outbox relay 把变更同步进 `search.engine` 选中的检索引擎，查询按引擎给出的顺序回表取行。
//! 默认用内存引擎与 SQLite 文件，换引擎只改配置，见 README。

mod article;
mod catalog;
mod handlers;
mod migration;
#[cfg(test)]
mod tests;

use catalog::CatalogPlugin;
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::plugins::search::sync::SyncRegistry;
use kxed::plugins::search::SearchPlugin;
use kxed::prelude::*;

const DEFAULTS: [(&str, &str); 2] = [
    ("database.url", "sqlite://search.sqlite?mode=rwc"),
    ("search.engine", "memory"),
];

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let mut loader = ConfigLoader::new().with_default("search.sync.enabled", true)?;
    for (path, value) in DEFAULTS {
        loader = loader.with_default(path, value)?;
    }
    App::exit_on_config_error(app(loader))?.run().await
}

pub(crate) fn app(loader: ConfigLoader) -> kxed::Result<App> {
    let repository = loader.load()?;
    let runtime = RuntimeConfig::from_repository(repository)?;
    let registry = SyncRegistry::new().register::<article::Article>();
    Ok(App::new()
        .runtime_config(runtime)
        .plugin(SeaOrmPlugin::new())
        .plugin(SearchPlugin::new().with_sync(registry))
        .plugin(CatalogPlugin)
        .routes(|router| {
            router
                .route("/articles", post(handlers::create))
                .route("/articles/{id}", delete(handlers::remove))
                .route("/articles/search", get(handlers::query));
        }))
}
