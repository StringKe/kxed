//! `database.read_connection` 的请求内 sticky：一个 HTTP 请求取过主库之后，同一请求里的 `ctx.read_db()` 也回到主库，刚写入的行不会因副本延迟读不到。标记放在每个请求自己的 task-local 里，不跨请求，也不跟着 `tokio::spawn` 走。

use crate::seaorm::DatabaseConfig;
use axum::extract::Request;
use axum::middleware::{from_fn, Next};
use axum::response::Response;
use kxed_core::plugin::{HttpStage, PluginResult, PluginRun};
use std::cell::Cell;

tokio::task_local! {
    static PRIMARY_USED: Cell<bool>;
}

/// `ctx.db()` 调用时记一次；不在请求作用域里（Task、命令、WebSocket 连接任务）时没有可记的地方。
pub(crate) fn mark_primary_used() {
    let _ = PRIMARY_USED.try_with(|used| used.set(true));
}

pub(crate) fn primary_used() -> bool {
    PRIMARY_USED.try_with(Cell::get).unwrap_or(false)
}

/// 只在配了读连接时给业务路由加作用域层，没配时 `read_db` 本来就是主库。
pub(crate) fn install(ctx: &PluginRun, config: &DatabaseConfig) -> PluginResult {
    if config.read_connection.is_none() {
        return Ok(());
    }
    ctx.http_transform(HttpStage::ApplicationHooks, |graphs| {
        graphs.layer_all(from_fn(scoped))
    })
}

async fn scoped(request: Request, next: Next) -> Response {
    PRIMARY_USED
        .scope(Cell::new(false), next.run(request))
        .await
}
