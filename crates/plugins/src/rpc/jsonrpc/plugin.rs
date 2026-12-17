//! `JsonRpcPlugin` 插件配置、方法别名与前缀映射，以及 Axum 路由挂载。

use super::flexible::{
    JsonRpcAuthenticator, JsonRpcCallCtx, JsonRpcDispatcher, JsonRpcFuture, SharedMethodHandler,
};
use super::protocol;
use super::strict::{JsonRpcProtocolErrorFormatter, JsonRpcStrictSingleOptions};
use super::types::{JsonRpcError, DEFAULT_MAX_BATCH_SIZE, DEFAULT_MAX_BODY_BYTES, DEFAULT_PATH};
use axum::http::Method;
use axum::routing::post;
use axum::Router;
use kxed_core::command::RouteInfo;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun,
};
use kxed_core::ConfigRepository;
use kxed_runtime::procedure::ProcedureTransportEndpoint;
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;

/// `JsonRpcPlugin::new()` 默认挂 `POST /jsonrpc`，将对外非流式 procedure 导出为标准 JSON-RPC 2.0 端点。
pub struct JsonRpcPlugin {
    path: String,
    max_batch_size: usize,
    max_body_bytes: usize,
    batch_enabled: bool,
    notifications_enabled: bool,
    require_object_params: bool,
    auth_before_parse: bool,
    strict_single: Option<JsonRpcStrictSingleOptions>,
    protocol_error_formatter: Option<Arc<dyn JsonRpcProtocolErrorFormatter>>,
    aliases: BTreeMap<String, String>,
    prefix_mappings: Vec<(String, String)>,
    authenticator: Option<Arc<dyn JsonRpcAuthenticator>>,
    dispatcher: Option<Arc<dyn JsonRpcDispatcher>>,
    method_handlers: BTreeMap<String, SharedMethodHandler>,
}

impl Default for JsonRpcPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl JsonRpcPlugin {
    /// 创建挂载在默认路径 `/jsonrpc`、批量上限 32 条的 JSON-RPC 2.0 插件实例。
    pub fn new() -> Self {
        Self {
            path: DEFAULT_PATH.to_owned(),
            max_batch_size: DEFAULT_MAX_BATCH_SIZE,
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
            batch_enabled: true,
            notifications_enabled: true,
            require_object_params: false,
            auth_before_parse: false,
            strict_single: None,
            protocol_error_formatter: None,
            aliases: BTreeMap::new(),
            prefix_mappings: Vec::new(),
            authenticator: None,
            dispatcher: None,
            method_handlers: BTreeMap::new(),
        }
    }

    /// 覆盖挂载路径，默认 `/jsonrpc`；必须以 `/` 开头、不以 `/` 结尾。
    #[must_use]
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = path.into();
        self
    }

    /// 设置批量请求允许的最大条目数，默认 32；必须大于 0。
    #[must_use]
    pub fn with_max_batch_size(mut self, max_batch_size: usize) -> Self {
        self.max_batch_size = max_batch_size;
        self
    }

    /// 设置单次 HTTP 请求体字节上限，默认 1 MiB；必须大于 0。
    #[must_use]
    pub fn with_max_body_bytes(mut self, max_body_bytes: usize) -> Self {
        self.max_body_bytes = max_body_bytes;
        self
    }

    /// 开关批量数组请求支持（默认 `true`）；设为 `false` 时数组请求直接返回 `-32600 Invalid Request`。
    #[must_use]
    pub fn with_batch_enabled(mut self, enabled: bool) -> Self {
        self.batch_enabled = enabled;
        self
    }

    /// 开关无 `id` 的 Notification 请求支持（默认 `true`）；设为 `false` 时拒绝无 `id` 请求并返回 `-32600`。
    #[must_use]
    pub fn with_notifications_enabled(mut self, enabled: bool) -> Self {
        self.notifications_enabled = enabled;
        self
    }

    /// 是否强制要求 `params` 必须是 JSON 对象（默认 `false`）；开启后缺失或非对象参数返回 `-32602`。
    #[must_use]
    pub fn with_require_object_params(mut self, required: bool) -> Self {
        self.require_object_params = required;
        self
    }

    /// 按需启用严格单请求模式：自动禁用批量数组与无 `id` 通知，并按选项启用字符串 `id`、未知/重复字段与先鉴权后解析约束。
    #[must_use]
    pub fn with_strict_single(mut self, options: JsonRpcStrictSingleOptions) -> Self {
        self.batch_enabled = false;
        self.notifications_enabled = false;
        self.auth_before_parse = options.is_auth_before_parse();
        self.strict_single = Some(options);
        self
    }

    /// 开关是否在读取和解析请求体 JSON 之前先执行鉴权（默认 `false`）。
    #[must_use]
    pub fn with_auth_before_parse(mut self, enabled: bool) -> Self {
        self.auth_before_parse = enabled;
        self
    }

    /// 注册自定义协议错误格式化器，按需覆写 `-32700`/`-32600`/`-32602` 等协议错误的 HTTP 状态码或响应体。
    #[must_use]
    pub fn with_protocol_error_formatter(
        mut self,
        formatter: Arc<dyn JsonRpcProtocolErrorFormatter>,
    ) -> Self {
        self.protocol_error_formatter = Some(formatter);
        self
    }

    /// 注册自定义鉴权提取器，替代默认的 Bearer/Session 鉴权流程。
    #[must_use]
    pub fn with_authenticator(mut self, authenticator: Arc<dyn JsonRpcAuthenticator>) -> Self {
        self.authenticator = Some(authenticator);
        self
    }

    /// 注册非 Procedure 自定义分发器；返回 `NotHandled` 时回退到标准 Procedure 注册表。
    #[must_use]
    pub fn with_dispatcher(mut self, dispatcher: Arc<dyn JsonRpcDispatcher>) -> Self {
        self.dispatcher = Some(dispatcher);
        self
    }

    /// 按方法名直接注册非 Procedure 异步处理器，优先级高于 `with_dispatcher` 与 Procedure 注册表。
    #[must_use]
    pub fn with_method_handler<F, Fut>(mut self, method: impl Into<String>, handler: F) -> Self
    where
        F: Fn(JsonRpcCallCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Value, JsonRpcError>> + Send + 'static,
    {
        let boxed: SharedMethodHandler =
            Arc::new(move |call| -> JsonRpcFuture<'static, _> { Box::pin(handler(call)) });
        self.method_handlers.insert(method.into(), boxed);
        self
    }

    /// 注册精确方法名别名，将外部调用名 `alias` 映射到目标 `procedure` 名，便于兼容存量 RPC 命名。
    #[must_use]
    pub fn with_method_alias(
        mut self,
        alias: impl Into<String>,
        procedure: impl Into<String>,
    ) -> Self {
        self.aliases.insert(alias.into(), procedure.into());
        self
    }

    /// 注册前缀映射，将以 `external_prefix` 开头的方法名改写为 `procedure_prefix` 开头（最长前缀优先）。
    #[must_use]
    pub fn with_prefix_mapping(
        mut self,
        external_prefix: impl Into<String>,
        procedure_prefix: impl Into<String>,
    ) -> Self {
        self.prefix_mappings
            .push((external_prefix.into(), procedure_prefix.into()));
        self
    }

    fn validate(&self) -> PluginResult {
        let shaped = self.path.len() > 1 && self.path.starts_with('/') && !self.path.ends_with('/');
        if !shaped {
            return Err(PluginError::config(
                "jsonrpc path must start with '/' and not end with '/'",
            ));
        }
        if self.max_batch_size == 0 {
            return Err(PluginError::config(
                "jsonrpc max_batch_size must be greater than 0",
            ));
        }
        if self.max_body_bytes == 0 {
            return Err(PluginError::config(
                "jsonrpc max_body_bytes must be greater than 0",
            ));
        }
        if self
            .strict_single
            .as_ref()
            .is_some_and(|opts| opts.max_id_bytes() == Some(0))
        {
            return Err(PluginError::config(
                "jsonrpc strict_single max_id_bytes must be greater than 0",
            ));
        }
        for (alias, procedure) in &self.aliases {
            if alias.trim().is_empty() || procedure.trim().is_empty() {
                return Err(PluginError::config(
                    "jsonrpc method alias and target procedure must not be empty",
                ));
            }
        }
        for (external_prefix, _) in &self.prefix_mappings {
            if external_prefix.is_empty() {
                return Err(PluginError::config(
                    "jsonrpc prefix mapping external prefix must not be empty",
                ));
            }
        }
        Ok(())
    }

    fn build_state(
        &self,
        error_formatter: Option<kxed_core::SharedErrorFormatter>,
    ) -> Arc<JsonRpcState> {
        let mut prefix_mappings = self.prefix_mappings.clone();
        prefix_mappings.sort_by_key(|entry| std::cmp::Reverse(entry.0.len()));
        Arc::new(JsonRpcState {
            max_batch_size: self.max_batch_size,
            max_body_bytes: self.max_body_bytes,
            batch_enabled: self.batch_enabled,
            notifications_enabled: self.notifications_enabled,
            require_object_params: self.require_object_params,
            auth_before_parse: self.auth_before_parse,
            strict_single: self.strict_single.clone(),
            protocol_error_formatter: self.protocol_error_formatter.clone(),
            error_formatter,
            aliases: self.aliases.clone(),
            prefix_mappings,
            authenticator: self.authenticator.clone(),
            dispatcher: self.dispatcher.clone(),
            method_handlers: self.method_handlers.clone(),
        })
    }
}

/// 挂入 Axum Router 的只读运行时状态。
pub(crate) struct JsonRpcState {
    pub(crate) max_batch_size: usize,
    pub(crate) max_body_bytes: usize,
    pub(crate) batch_enabled: bool,
    pub(crate) notifications_enabled: bool,
    pub(crate) require_object_params: bool,
    pub(crate) auth_before_parse: bool,
    pub(crate) strict_single: Option<JsonRpcStrictSingleOptions>,
    pub(crate) protocol_error_formatter: Option<Arc<dyn JsonRpcProtocolErrorFormatter>>,
    pub(crate) error_formatter: Option<kxed_core::SharedErrorFormatter>,
    aliases: BTreeMap<String, String>,
    prefix_mappings: Vec<(String, String)>,
    pub(crate) authenticator: Option<Arc<dyn JsonRpcAuthenticator>>,
    pub(crate) dispatcher: Option<Arc<dyn JsonRpcDispatcher>>,
    pub(crate) method_handlers: BTreeMap<String, SharedMethodHandler>,
}

impl JsonRpcState {
    /// 依次按精确别名、最长前缀映射解析目标 procedure 名，未命中则保持原名。
    pub(crate) fn resolve_method<'a>(&'a self, method: &'a str) -> Cow<'a, str> {
        if let Some(target) = self.aliases.get(method) {
            return Cow::Borrowed(target.as_str());
        }
        for (external, target) in &self.prefix_mappings {
            if let Some(rest) = method.strip_prefix(external.as_str()) {
                return Cow::Owned(format!("{target}{rest}"));
            }
        }
        Cow::Borrowed(method)
    }
}

impl Plugin for JsonRpcPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.publish(ProcedureTransportEndpoint::exact_post(self.path.clone()));
    }

    fn check_config(&self, _probe: &kxed_core::plugin::ProcessLocalProbe) -> PluginResult {
        self.validate()
    }

    fn routes(&self, _config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        Ok(vec![RouteInfo::http([Method::POST], self.path.as_str())])
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        self.validate()?;
        let path = self.path.clone();
        let error_formatter = ctx
            .app_state()
            .get::<kxed_core::SharedErrorFormatter>()
            .map(|f| (*f).clone());
        let state = self.build_state(error_formatter);
        let mounted = Router::new()
            .route(&path, post(protocol::handle))
            .with_state(state);
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            graphs.merge_main(mounted)
        })
    }
}
