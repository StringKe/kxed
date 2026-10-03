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

async fn increment(Path(id): Path<String>) -> Result<String, AppErr> {
    call(&id, CounterCall::Increment).await
}

async fn read(Path(id): Path<String>) -> Result<String, AppErr> {
    call(&id, CounterCall::Get).await
}

async fn call(id: &str, call: CounterCall) -> Result<String, AppErr> {
    let id = ResidentId::new(id)
        .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    let counter = kxed::resident::<Counter>(id)
        .map_err(|error| AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
    let value = counter.call(call).await.map_err(call_error)?;
    Ok(format!("{value}\n"))
}

/// 503 只给确定没有写入的错误，调用方退避重试即由新激活从库里重读；增量写入失败（业务错误）
/// 与超时、中断可能已经落库，不能盲目重发。
fn call_error(error: ResidentCallError<String>) -> AppErr {
    let status = match error {
        ResidentCallError::Activate(_)
        | ResidentCallError::Unavailable
        | ResidentCallError::Busy
        | ResidentCallError::Superseded
        | ResidentCallError::Closed => StatusCode::SERVICE_UNAVAILABLE,
        ResidentCallError::Timeout => StatusCode::GATEWAY_TIMEOUT,
        ResidentCallError::Interrupted | ResidentCallError::ReplyUndeliverable => {
            StatusCode::BAD_GATEWAY
        }
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    AppErr::new(status, error.to_string())
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}
