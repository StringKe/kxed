//! Resident 状态落在 SQL 里，用 `ctx.fence()` 做条件写：N>1 时归属迁移后前任的迟到写入被数据库拒绝。
//! 单进程默认用 SQLite 文件；多进程把 `KXED__DATABASE__URL` 指向所有进程共享的 PostgreSQL。

mod counter;
mod schema;
mod store;
#[cfg(test)]
mod tests;

use counter::{Counter, Get, Increment};
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;

const DEFAULT_DATABASE: &str = "sqlite://resident-sql.sqlite?mode=rwc";

#[kxed::tokio::main]
async fn main() -> Result<(), String> {
    let loader = ConfigLoader::new()
        .with_default("database.url", DEFAULT_DATABASE)
        .map_err(text)?;
    App::exit_on_config_error(app(loader))?
        .run()
        .await
        .map_err(text)
}

pub(crate) fn app(loader: ConfigLoader) -> Result<App, String> {
    let repository = loader.load().map_err(text)?;
    let runtime = RuntimeConfig::from_repository(repository).map_err(text)?;
    Ok(App::new()
        .runtime_config(runtime)
        .plugin(SeaOrmPlugin::new())
        .plugin(schema::SchemaPlugin)
        .routes(|router| {
            router.route("/counters/{id}", post(increment).get(read));
        }))
}

async fn increment(ctx: AppCtx, Path(id): Path<String>) -> Result<String, AppErr> {
    let counter = ctx.resident::<Counter>(ResidentId::new(id)?)?;
    let value = counter.call(Increment).await?;
    Ok(format!("{value}\n"))
}

async fn read(ctx: AppCtx, Path(id): Path<String>) -> Result<String, AppErr> {
    let counter = ctx.resident::<Counter>(ResidentId::new(id)?)?;
    let value = counter.call(Get).await?;
    Ok(format!("{value}\n"))
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}
