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

#[kxed::main]
async fn main() -> kxed::Result<()> {
    app(ConfigLoader::new())?.run().await
}

pub(crate) fn app(loader: ConfigLoader) -> kxed::Result<App> {
    Ok(App::new()
        .config(loader.with_default("database.url", DEFAULT_DATABASE)?)
        .plugin(SeaOrmPlugin::new().migrate::<schema::Migrator>(schema::lock()))
        .routes(|router| {
            router.route("/counters/{id}", post(increment).get(read));
        }))
}

async fn increment(ctx: AppCtx, Path(id): Path<String>) -> Result<String, AppErr> {
    let value = ctx.resident::<Counter>(id).call(Increment).await?;
    Ok(format!("{value}\n"))
}

async fn read(ctx: AppCtx, Path(id): Path<String>) -> Result<String, AppErr> {
    let value = ctx.resident::<Counter>(id).call(Get).await?;
    Ok(format!("{value}\n"))
}
