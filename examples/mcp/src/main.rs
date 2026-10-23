//! MCP server 与业务路由共用一个端口：rmcp Streamable HTTP 服务经 `App::axum_router` 挂到 `/mcp`，
//! 与 `/orders/{order}` 同在 Auth 层之后，tool 与 HTTP handler 调同一个业务 service。

mod access;
mod mcp;
mod orders;
#[cfg(test)]
mod tests;

use kxed::plugins::auth::AuthPlugin;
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
        .axum_router(mcp::router())
        .routes(|router| {
            router.route("/orders/{order}", get(orders::show));
        }))
}
