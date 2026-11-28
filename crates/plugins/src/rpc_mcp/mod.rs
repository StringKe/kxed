//! procedure 的 MCP server：`tools/list` 由 describe 生成，`tools/call` 经 `Session::call`，授权、校验、限流、幂等与错误码与 HTTP 同一条流水线。

mod protocol;

use axum::http::Method;
use axum::routing::post;
use axum::Router;
use kxed_core::command::RouteInfo;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun,
};
use kxed_core::ConfigRepository;
use kxed_runtime::procedure::ProcedureTransportEndpoint;

/// `McpPlugin::new()` 挂 `POST /mcp`（Streamable HTTP，无会话模式），导出对外且非 subscription 的 procedure。
pub struct McpPlugin {
    path: String,
}

impl Default for McpPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl McpPlugin {
    /// 创建挂载在默认路径 `/mcp` 的 MCP 服务插件实例。
    pub fn new() -> Self {
        Self {
            path: "/mcp".to_owned(),
        }
    }

    /// 覆盖挂载路径，默认 `/mcp`；必须以 `/` 开头、不以 `/` 结尾。
    #[must_use]
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = path.into();
        self
    }
}

impl Plugin for McpPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.publish(ProcedureTransportEndpoint::exact_post(self.path.clone()));
    }

    fn check_config(&self, _probe: &kxed_core::plugin::ProcessLocalProbe) -> PluginResult {
        check_path(&self.path)
    }

    fn routes(&self, _config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        Ok(vec![RouteInfo::http([Method::POST], self.path.as_str())])
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        check_path(&self.path)?;
        let path = self.path.clone();
        let mounted = Router::new().route(&path, post(protocol::handle));
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            graphs.merge_main(mounted)
        })
    }
}

fn check_path(path: &str) -> PluginResult {
    let shaped = path.len() > 1 && path.starts_with('/') && !path.ends_with('/');
    if shaped {
        Ok(())
    } else {
        Err(PluginError::config(
            "mcp path must start with '/' and not end with '/'",
        ))
    }
}
