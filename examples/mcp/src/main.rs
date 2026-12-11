//! 同一个 `#[query(name = "order_status", get = "/orders/{order}")]` 同时暴露标准 REST、`POST /_rpc/order_status` 与 `McpPlugin` 自动导出的 `POST /mcp`（共用 `AuthPlugin` JWT 与同一条流水线）。

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    kxed_example_mcp::app(ConfigLoader::new())?.run().await
}
