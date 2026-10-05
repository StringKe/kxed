//! Resident 状态落在 SQL 里，用 `ctx.fence()` 做条件写：N>1 时归属迁移后前任的迟到写入被数据库拒绝。
//! 单进程默认用 SQLite 文件；多进程把 `KXED__DATABASE__URL` 指向所有进程共享的 PostgreSQL。

mod counter;
mod store;
#[cfg(test)]
mod tests;

use counter::{Counter, CounterCall};
use kxed::axum::http::StatusCode;
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;

const DEFAULT_DATABASE: &str = "sqlite://resident-sql.sqlite?mode=rwc";

#[kxed::tokio::main]
async fn main() -> Result<(), String> {
    let _logs = kxed::logging::init().map_err(text)?;
    let loader = ConfigLoader::new()
        .with_default("database.url", DEFAULT_DATABASE)
        .map_err(text)?;
    app(loader)?.run().await.map_err(text)
}

pub(crate) fn app(loader: ConfigLoader) -> Result<App, String> {
    let repository = loader.load().map_err(text)?;
    let runtime = RuntimeConfig::from_repository(repository).map_err(text)?;
    Ok(App::new()
        .runtime_config(runtime)
        .plugin(SeaOrmPlugin::new())
        .routes(|router| {
            router.route("/counters/{id}", post(increment).get(read));
        }))
}

async fn increment(ctx: AppCtx, Path(id): Path<String>) -> Result<String, AppErr> {
    call(&ctx, &id, CounterCall::Increment).await
}

async fn read(ctx: AppCtx, Path(id): Path<String>) -> Result<String, AppErr> {
    call(&ctx, &id, CounterCall::Get).await
}

async fn call(ctx: &AppCtx, id: &str, call: CounterCall) -> Result<String, AppErr> {
    let id = ResidentId::new(id)
        .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    let counter = ctx.resident::<Counter>(id)?;
    let value = counter.call(call).await.map_err(|error| match error {
        // 激活失败时 handler 没有运行、没有写入，调用方退避重试即由新激活从库里重读；
        // 框架把它当业务错误给 500，这里改成可重试的 503。
        ResidentCallError::Activate(_) => {
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string())
        }
        other => other.into(),
    })?;
    Ok(format!("{value}\n"))
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}
