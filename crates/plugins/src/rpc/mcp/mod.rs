//! procedure 的 MCP server：默认平铺模式导出全部对外值调用 procedure，可选后台治理模式经 `search_tools` + `execute_tools` 两步发现与执行。

mod governance;
mod protocol;
#[cfg(test)]
mod protocol_tests;
mod restricted;
mod schema;

pub use governance::{EXECUTE_TOOLS_NAME, SEARCH_TOOLS_NAME};
pub use kxed_runtime::procedure::{ProcedureGovernance, ProcedureRisk};
pub use restricted::{
    RestrictedMcpAuthError, RestrictedMcpAuthenticator, RestrictedMcpConfig, RestrictedMcpIdentity,
    RestrictedMcpRequest, DEFAULT_RESTRICTED_MAX_RESPONSE_BYTES, DEFAULT_RESTRICTED_TIMEOUT,
};

use axum::http::Method;
use axum::routing::post;
use axum::Router;
use kxed_core::command::RouteInfo;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun,
};
use kxed_core::ConfigRepository;
use kxed_runtime::procedure::{Procedure, ProcedureTransportEndpoint};
use restricted::{RestrictedMcpBuilder, RestrictedMcpRuntime};
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;

/// `search_tools` 默认返回条数。
pub const DEFAULT_SEARCH_LIMIT: usize = 10;
/// `search_tools` 允许请求的最大返回条数。
pub const DEFAULT_MAX_SEARCH_LIMIT: usize = 50;
/// `execute_tools` 单次批量调用允许的最大条目数。
pub const DEFAULT_MAX_EXECUTE_CALLS: usize = 16;

/// MCP 后台治理模式配置：控制搜索返回上限、批量执行上限与高危演练提示策略。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpGovernanceConfig {
    default_search_limit: usize,
    max_search_limit: usize,
    max_execute_calls: usize,
    advise_dry_run_on_high_risk: bool,
}

impl Default for McpGovernanceConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl McpGovernanceConfig {
    /// 创建默认治理配置（默认搜索 10 条、上限 50 条、批量最多 16 条、高危变更建议先 `dry_run`）。
    pub fn new() -> Self {
        Self {
            default_search_limit: DEFAULT_SEARCH_LIMIT,
            max_search_limit: DEFAULT_MAX_SEARCH_LIMIT,
            max_execute_calls: DEFAULT_MAX_EXECUTE_CALLS,
            advise_dry_run_on_high_risk: true,
        }
    }

    /// 设置 `search_tools` 未传 `limit` 时的默认返回条数。
    #[must_use]
    pub fn with_default_search_limit(mut self, limit: usize) -> Self {
        self.default_search_limit = limit;
        self
    }

    /// 设置 `search_tools` 允许返回的最大条数上限。
    #[must_use]
    pub fn with_max_search_limit(mut self, limit: usize) -> Self {
        self.max_search_limit = limit;
        self
    }

    /// 设置 `execute_tools` 单次允许执行的最大批量调用数。
    #[must_use]
    pub fn with_max_execute_calls(mut self, limit: usize) -> Self {
        self.max_execute_calls = limit;
        self
    }

    /// 设置是否对 `risk = "high"` 且支持演练的工具在检索结果中输出 `dry_run_recommended` 提示。
    #[must_use]
    pub fn with_advise_dry_run_on_high_risk(mut self, advise: bool) -> Self {
        self.advise_dry_run_on_high_risk = advise;
        self
    }

    pub fn default_search_limit(&self) -> usize {
        self.default_search_limit
    }

    pub fn max_search_limit(&self) -> usize {
        self.max_search_limit
    }

    pub fn max_execute_calls(&self) -> usize {
        self.max_execute_calls
    }

    pub fn should_advise_dry_run_on_high_risk(&self) -> bool {
        self.advise_dry_run_on_high_risk
    }

    fn validate(&self) -> PluginResult {
        if self.default_search_limit == 0 {
            return Err(PluginError::config(
                "mcp governance default_search_limit must be greater than 0",
            ));
        }
        if self.max_search_limit < self.default_search_limit {
            return Err(PluginError::config(
                "mcp governance max_search_limit must be >= default_search_limit",
            ));
        }
        if self.max_execute_calls == 0 {
            return Err(PluginError::config(
                "mcp governance max_execute_calls must be greater than 0",
            ));
        }
        Ok(())
    }
}

pub(crate) enum McpModeState {
    Flat,
    Governance(McpGovernanceConfig),
    Restricted(RestrictedMcpRuntime),
}

pub(crate) struct McpState {
    pub(crate) mode: McpModeState,
}

enum McpPluginMode {
    Flat,
    Governance(McpGovernanceConfig),
    Restricted(RestrictedMcpBuilder),
}

/// `McpPlugin::new()` 挂 `POST /mcp`（Streamable HTTP，无会话模式），导出对外且非 subscription 的 procedure；
/// `McpPlugin::restricted(...)` 启用显式只读查询注册模式，强制 PAT 验证与单请求 Cedar 裁决且无平铺回退。
pub struct McpPlugin {
    path: String,
    mode: McpPluginMode,
    config_error: Option<String>,
}

impl Default for McpPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl McpPlugin {
    /// 创建挂载在默认路径 `/mcp` 的平铺模式 MCP 服务插件实例。
    pub fn new() -> Self {
        Self {
            path: "/mcp".to_owned(),
            mode: McpPluginMode::Flat,
            config_error: None,
        }
    }

    /// 创建显式受限只读查询模式 MCP 服务插件：仅暴露经 `.with_query::<P>(...)` 显式注册的内部查询，无平铺回退。
    pub fn restricted(authenticator: impl RestrictedMcpAuthenticator) -> Self {
        Self::restricted_with_config(authenticator, RestrictedMcpConfig::default())
    }

    /// 使用自定义单请求预算配置创建显式受限只读查询模式 MCP 服务插件。
    pub fn restricted_with_config(
        authenticator: impl RestrictedMcpAuthenticator,
        config: RestrictedMcpConfig,
    ) -> Self {
        Self {
            path: "/mcp".to_owned(),
            mode: McpPluginMode::Restricted(RestrictedMcpBuilder::new(
                Arc::new(authenticator),
                config,
            )),
            config_error: None,
        }
    }

    /// 覆盖挂载路径，默认 `/mcp`；必须以 `/` 开头、不以 `/` 结尾。
    #[must_use]
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = path.into();
        self
    }

    /// 启用后台治理模式：`tools/list` 精简暴露 `search_tools` 与 `execute_tools`，支持按权限搜索、风险提示、`dry_run` 与乐观锁/幂等透传。
    #[must_use]
    pub fn with_governance_mode(self) -> Self {
        self.with_governance_config(McpGovernanceConfig::default())
    }

    /// 使用自定义治理配置启用后台治理模式。
    #[must_use]
    pub fn with_governance_config(mut self, config: McpGovernanceConfig) -> Self {
        if matches!(self.mode, McpPluginMode::Restricted(_)) {
            self.config_error =
                Some("restricted mcp mode cannot be combined with governance mode".to_owned());
            return self;
        }
        self.mode = McpPluginMode::Governance(config);
        self
    }

    /// 在受限模式下显式注册一个强类型只读查询 procedure，绑定产品能力码与精确 read Cedar Action。
    #[must_use]
    pub fn with_query<P>(
        mut self,
        product_scope: impl Into<String>,
        cedar_action: impl Into<String>,
    ) -> Self
    where
        P: Procedure,
        P::Output: Serialize,
    {
        match &mut self.mode {
            McpPluginMode::Restricted(builder) => {
                builder.push_query::<P>(product_scope.into(), cedar_action.into());
            }
            _ => {
                self.config_error = Some(
                    "McpPlugin::with_query is only available in restricted mode (use McpPlugin::restricted)"
                        .to_owned(),
                );
            }
        }
        self
    }

    /// 设置受限模式单请求超时上限（默认 4 秒）。
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        match &mut self.mode {
            McpPluginMode::Restricted(builder) => builder.set_timeout(timeout),
            _ => {
                self.config_error =
                    Some("McpPlugin::with_timeout is only available in restricted mode".to_owned());
            }
        }
        self
    }

    /// 设置受限模式单响应体最大字节数（默认 64 KiB）。
    #[must_use]
    pub fn with_max_response_bytes(mut self, max_bytes: usize) -> Self {
        match &mut self.mode {
            McpPluginMode::Restricted(builder) => builder.set_max_response_bytes(max_bytes),
            _ => {
                self.config_error = Some(
                    "McpPlugin::with_max_response_bytes is only available in restricted mode"
                        .to_owned(),
                );
            }
        }
        self
    }

    fn validate_all(&self) -> PluginResult {
        check_path(&self.path)?;
        if let Some(message) = &self.config_error {
            return Err(PluginError::config(message.clone()));
        }
        match &self.mode {
            McpPluginMode::Flat => Ok(()),
            McpPluginMode::Governance(config) => config.validate(),
            McpPluginMode::Restricted(builder) => builder.validate(),
        }
    }
}

impl Plugin for McpPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.publish(ProcedureTransportEndpoint::exact_post(self.path.clone()));
    }

    fn check_config(&self, _probe: &kxed_core::plugin::ProcessLocalProbe) -> PluginResult {
        self.validate_all()
    }

    fn routes(&self, _config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        Ok(vec![RouteInfo::http([Method::POST], self.path.as_str())])
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        self.validate_all()?;
        let path = self.path.clone();
        let mode = match &self.mode {
            McpPluginMode::Flat => McpModeState::Flat,
            McpPluginMode::Governance(config) => McpModeState::Governance(config.clone()),
            McpPluginMode::Restricted(builder) => {
                McpModeState::Restricted(builder.build_runtime()?)
            }
        };
        let state = Arc::new(McpState { mode });
        let mounted = Router::new()
            .route(&path, post(protocol::handle))
            .with_state(state);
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
