//! procedure 的 MCP server：默认平铺模式导出全部对外值调用 procedure，可选后台治理模式经 `search_tools` + `execute_tools` 两步发现与执行。

mod events;
mod governance;
mod protocol;
#[cfg(test)]
mod protocol_tests;
mod restricted;
mod schema;

pub use events::{McpAuditOutcome, McpEvent, McpEventHook};
pub use governance::{
    McpGovernanceConfig, DEFAULT_MAX_EXECUTE_CALLS, DEFAULT_MAX_SEARCH_LIMIT, DEFAULT_SEARCH_LIMIT,
    EXECUTE_TOOLS_NAME, SEARCH_TOOLS_NAME,
};
pub use kxed_runtime::procedure::{ProcedureGovernance, ProcedureRisk};
pub use restricted::{
    RestrictedMcpAuthError, RestrictedMcpAuthenticator, RestrictedMcpConfig, RestrictedMcpIdentity,
    RestrictedMcpRequest, DEFAULT_RESTRICTED_MAX_RESPONSE_BYTES, DEFAULT_RESTRICTED_TIMEOUT,
};

use axum::http::Method;
use axum::routing::post;
use axum::Router;
use events::{validate_resource_metadata_url, SharedMcpEventHook};
use kxed_core::command::RouteInfo;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginDeclaration, PluginError, PluginResult, PluginRun,
};
use kxed_core::ConfigRepository;
use kxed_runtime::procedure::{Procedure, ProcedureTransportEndpoint};
use restricted::{RestrictedMcpBuilder, RestrictedMcpRuntime};
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;

pub(crate) enum McpModeState {
    Flat,
    Governance(McpGovernanceConfig),
    Restricted(RestrictedMcpRuntime),
}

pub(crate) struct McpState {
    pub(crate) mode: McpModeState,
    pub(crate) resource_metadata_url: Option<String>,
    pub(crate) event_hook: Option<SharedMcpEventHook>,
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
    resource_metadata_url: Option<String>,
    event_hook: Option<SharedMcpEventHook>,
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
            resource_metadata_url: None,
            event_hook: None,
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
            resource_metadata_url: None,
            event_hook: None,
            config_error: None,
        }
    }

    /// 覆盖挂载路径，默认 `/mcp`；必须以 `/` 开头、不以 `/` 结尾。
    #[must_use]
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = path.into();
        self
    }

    /// 配置可选 RFC 9728 受保护资源元数据 URL；MCP 返回 HTTP 401 时自动写入 `WWW-Authenticate` 响应头。
    #[must_use]
    pub fn with_resource_metadata_url(mut self, url: impl Into<String>) -> Self {
        self.resource_metadata_url = Some(url.into());
        self
    }

    /// 注册统一脱敏调用/拒绝事件钩子（可用于桥接 `EventEmitter`、审计或指标采集）。
    #[must_use]
    pub fn with_event_hook(mut self, hook: impl McpEventHook) -> Self {
        self.event_hook = Some(Arc::new(hook));
        self
    }

    /// 注册共享引用形式的统一脱敏调用/拒绝事件钩子。
    #[must_use]
    pub fn with_shared_event_hook(mut self, hook: Arc<dyn McpEventHook>) -> Self {
        self.event_hook = Some(hook);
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
        if let Some(url) = &self.resource_metadata_url {
            validate_resource_metadata_url(url)?;
        }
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
        if matches!(self.mode, McpPluginMode::Restricted(_)) {
            // 受限模式自带独立 PAT 验签，必须作为 Passthrough 路径注册以跳过外层 AuthLayer 的 Bearer 预检，
            // 不能发布为 Anonymous 的 ProcedureTransportEndpoint；合入 core 后可切换为 after_capability::<AuthCapability>()。
            #[cfg(feature = "auth")]
            {
                declaration.after::<crate::auth::AuthPlugin>();
                #[cfg(feature = "livecell-fly-seaorm")]
                declaration.after::<crate::livecell::FlyDatabaseAccountPlugin>();
                #[cfg(feature = "livecell-fly")]
                declaration.after::<crate::livecell::FlyStatelessSpokePlugin>();
            }
        } else {
            declaration.publish(ProcedureTransportEndpoint::exact_post(self.path.clone()));
        }
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        if matches!(self.mode, McpPluginMode::Restricted(_)) {
            #[cfg(feature = "auth")]
            if let Some(paths) = ctx.app_state().get::<crate::auth::AnonymousPaths>() {
                paths.register_passthrough_exact(&self.path)?;
            }
            #[cfg(not(feature = "auth"))]
            let _ = ctx;
        }
        Ok(())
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
        let state = Arc::new(McpState {
            mode,
            resource_metadata_url: self.resource_metadata_url.clone(),
            event_hook: self.event_hook.clone(),
        });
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
