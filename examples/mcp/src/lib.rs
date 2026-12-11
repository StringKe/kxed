//! MCP 示例库入口：同时导出平铺模式 `app` 与受限只读模式 `restricted::app`。

pub mod access;
pub mod orders;
pub mod restricted;
#[cfg(test)]
mod tests;

use kxed::plugins::auth::AuthPlugin;
use kxed::plugins::rpc::mcp::McpPlugin;
use kxed::prelude::*;
use orders::Orders;

pub fn app(loader: ConfigLoader) -> kxed::Result<App> {
    Ok(App::new()
        .config(access::require_auth(loader)?)
        .provide(Orders::demo())
        .plugin(AuthPlugin::new())
        .plugin(McpPlugin::new()))
}
