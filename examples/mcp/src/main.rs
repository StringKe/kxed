//! 同一个 `#[query(name = "order_status", get = "/orders/{order}")]` 同时暴露标准 REST、`POST /_rpc/order_status` 与 `McpPlugin` 自动导出的 `POST /mcp`（共用 `AuthPlugin` JWT 与同一条流水线）。

mod access;
mod orders;
#[cfg(test)]
mod tests;

use kxed::plugins::auth::AuthPlugin;
use kxed::plugins::rpc::mcp::McpPlugin;
use kxed::prelude::*;
use orders::Orders;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    app(ConfigLoader::new())?.run().await
}

pub(crate) fn app(loader: ConfigLoader) -> kxed::Result<App> {
    Ok(App::new()
        .config(access::require_auth(loader)?)
        .provide(Orders::demo())
        .plugin(AuthPlugin::new())
        .plugin(McpPlugin::new()))
}
