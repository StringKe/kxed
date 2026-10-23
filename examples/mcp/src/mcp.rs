//! MCP server：rmcp 的 Streamable HTTP 服务挂在 `/mcp`，tool 从请求扩展取 `AppCtx`，
//! 与 HTTP handler 拿到同一个认证身份与业务 state。

use crate::orders::{self, Order};
use kxed::axum::http::request::Parts;
use kxed::axum::Router;
use kxed::prelude::*;
use rmcp::handler::server::common::Extension;
use rmcp::handler::server::wrapper::{Json as ToolJson, Parameters};
use rmcp::schemars::{self, JsonSchema};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{tool, tool_handler, tool_router, ServerHandler};
use std::sync::Arc;

pub(crate) const PATH: &str = "/mcp";

#[derive(Deserialize, JsonSchema)]
pub(crate) struct OrderLookup {
    #[schemars(description = "Order number")]
    order: u64,
}

#[derive(Clone)]
pub(crate) struct OrderTools;

// 业务错误按 MCP 约定作为 tool 结果返回（`isError: true`），模型能读到原因；协议错误才走 JSON-RPC error。
#[tool_router]
impl OrderTools {
    #[tool(description = "Look up one of the caller's orders by its number")]
    async fn order_status(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(OrderLookup { order }): Parameters<OrderLookup>,
    ) -> Result<ToolJson<Order>, String> {
        let ctx = AppCtx::from_extensions(&parts.extensions).map_err(|error| error.to_string())?;
        orders::lookup(&ctx, order)
            .await
            .map(ToolJson)
            .map_err(|error| error.to_string())
    }
}

#[tool_handler(
    name = "kxed-example-mcp",
    instructions = "Order lookup for the signed-in customer"
)]
impl ServerHandler for OrderTools {}

/// 无会话模式：每个 POST 独立处理，不需要 `initialize` 与 `Mcp-Session-Id`，多进程部署时请求落在哪个进程都一样；
/// 结果是一条 JSON 而不是 SSE 长流，请求照常受 `handler_timeout` 与停机收尾约束。
pub(crate) fn router() -> Router {
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true);
    let service = StreamableHttpService::new(
        || Ok(OrderTools),
        Arc::new(NeverSessionManager::default()),
        config,
    );
    Router::new().nest_service(PATH, service)
}
