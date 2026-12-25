//! `JsonRpcRouter`：可独立构建的 JSON-RPC 2.0 Axum Router，支持严格单请求解码、先鉴权后解析、
//! 自定义协议错误格式与方法分发；既可交给 `JsonRpcPlugin` 挂主路由，也可直接挂到独立 HTTP 监听。

use super::events::{JsonRpcEventHook, SharedJsonRpcEventHook, validate_resource_metadata_url};
use super::flexible::{
    JsonRpcAuthenticator, JsonRpcCallCtx, JsonRpcDispatcher, JsonRpcFuture, SharedMethodHandler,
};
use super::plugin::JsonRpcState;
use super::protocol;
use super::strict::{JsonRpcProtocolErrorFormatter, JsonRpcStrictSingleOptions};
use super::types::{DEFAULT_MAX_BATCH_SIZE, DEFAULT_MAX_BODY_BYTES, DEFAULT_PATH, JsonRpcError};
use axum::Router;
use axum::routing::post;
use kxed_core::HttpListenerService;
use kxed_core::plugin::{PluginError, PluginResult};
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;

/// 可独立挂载的 JSON-RPC 2.0 路由构建器（默认关闭 Procedure 注册表回退，仅响应显式注册的方法与分发器）。
pub struct JsonRpcRouter {
    path: String,
    max_batch_size: usize,
    max_body_bytes: usize,
    explicit_max_body_bytes: bool,
    batch_enabled: bool,
    notifications_enabled: bool,
    require_params_field: bool,
    require_object_params: bool,
    auth_before_parse: bool,
    strict_single: Option<JsonRpcStrictSingleOptions>,
    protocol_error_formatter: Option<Arc<dyn JsonRpcProtocolErrorFormatter>>,
    procedure_fallback: bool,
    aliases: BTreeMap<String, String>,
    prefix_mappings: Vec<(String, String)>,
    authenticator: Option<Arc<dyn JsonRpcAuthenticator>>,
    dispatcher: Option<Arc<dyn JsonRpcDispatcher>>,
    method_handlers: BTreeMap<String, SharedMethodHandler>,
    resource_metadata_url: Option<String>,
    event_hook: Option<SharedJsonRpcEventHook>,
}

impl Default for JsonRpcRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl JsonRpcRouter {
    /// 创建独立 JSON-RPC 2.0 路由构建器：默认路径 `/jsonrpc`，默认关闭全局 Procedure 回退以隔离端口方法面。
    pub fn new() -> Self {
        Self {
            path: DEFAULT_PATH.to_owned(),
            max_batch_size: DEFAULT_MAX_BATCH_SIZE,
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
            explicit_max_body_bytes: false,
            batch_enabled: true,
            notifications_enabled: true,
            require_params_field: false,
            require_object_params: false,
            auth_before_parse: false,
            strict_single: None,
            protocol_error_formatter: None,
            procedure_fallback: false,
            aliases: BTreeMap::new(),
            prefix_mappings: Vec::new(),
            authenticator: None,
            dispatcher: None,
            method_handlers: BTreeMap::new(),
            resource_metadata_url: None,
            event_hook: None,
        }
    }

    /// 返回当前配置的挂载路径。
    pub fn path(&self) -> &str {
        &self.path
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
    /// 经 [`Self::into_listener_service`] 挂到独立 HTTP 监听时，同步覆写该独立监听的请求体上限（不影响主端口）。
    #[must_use]
    pub fn with_max_body_bytes(mut self, max_body_bytes: usize) -> Self {
        self.max_body_bytes = max_body_bytes;
        self.explicit_max_body_bytes = true;
        self
    }

    pub(crate) fn explicit_max_body_bytes(&self) -> Option<usize> {
        self.explicit_max_body_bytes.then_some(self.max_body_bytes)
    }

    value_builders! {
        /// 开关批量数组请求支持（默认 `true`）；设为 `false` 时数组请求直接返回 `-32600 Invalid Request`。
        #[must_use]
        with_batch_enabled(enabled: bool) => batch_enabled = enabled;
        /// 开关无 `id` 的 Notification 请求支持（默认 `true`）；设为 `false` 时拒绝无 `id` 请求并返回 `-32600`。
        #[must_use]
        with_notifications_enabled(enabled: bool) => notifications_enabled = enabled;
        /// 是否强制要求请求对象显式包含 `params` 字段（默认 `false`）；开启后省略 `params` 字段返回 `-32600 Invalid Request`，显式 `params: null`、对象或数组可继续通过。
        #[must_use]
        with_require_params_field(required: bool) => require_params_field = required;
        /// 是否强制要求 `params` 必须是 JSON 对象（默认 `false`）；开启后缺失或非对象参数返回 `-32602`。
        #[must_use]
        with_require_object_params(required: bool) => require_object_params = required;
    }

    /// 按需启用严格单请求模式：自动禁用批量数组与无 `id` 通知，并按选项启用字符串 `id`、未知/重复字段、必传 `params` 字段与先鉴权后解析约束。
    #[must_use]
    pub fn with_strict_single(mut self, options: JsonRpcStrictSingleOptions) -> Self {
        self.batch_enabled = false;
        self.notifications_enabled = false;
        self.auth_before_parse = options.is_auth_before_parse();
        if options.is_params_field_required() {
            self.require_params_field = true;
        }
        self.strict_single = Some(options);
        self
    }

    /// 开关是否在读取和解析请求体 JSON 之前先执行鉴权（默认 `false`）。
    #[must_use]
    pub fn with_auth_before_parse(mut self, enabled: bool) -> Self {
        self.auth_before_parse = enabled;
        self
    }

    /// 开关自定义处理器与分发器未命中时是否回退到全局 Procedure 注册表（`JsonRpcRouter::new()` 默认 `false`）。
    #[must_use]
    pub fn with_procedure_fallback(mut self, enabled: bool) -> Self {
        self.procedure_fallback = enabled;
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

    /// 配置可选 RFC 9728 受保护资源元数据 URL；返回 HTTP 401 时自动附加 `WWW-Authenticate` 响应头。
    #[must_use]
    pub fn with_resource_metadata_url(mut self, url: impl Into<String>) -> Self {
        self.resource_metadata_url = Some(url.into());
        self
    }

    /// 注册统一脱敏事件发射钩子（预留给宿主桥接 `EventEmitter` 或审计管线）。
    #[must_use]
    pub fn with_event_hook(mut self, hook: impl JsonRpcEventHook) -> Self {
        self.event_hook = Some(Arc::new(hook));
        self
    }

    /// 注册共享引用形式的统一脱敏事件发射钩子。
    #[must_use]
    pub fn with_shared_event_hook(mut self, hook: Arc<dyn JsonRpcEventHook>) -> Self {
        self.event_hook = Some(hook);
        self
    }

    /// 注册非 Procedure 自定义分发器；返回 `NotHandled` 时按 `procedure_fallback` 决定是否回退 Procedure 注册表。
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

    /// 注册精确方法名别名，将外部调用名 `alias` 映射到目标 `procedure` 名。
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

    /// 校验路径、批量与严格单请求配置。
    pub fn validate(&self) -> PluginResult {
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
        if let Some(url) = &self.resource_metadata_url {
            validate_resource_metadata_url(url)?;
        }
        Ok(())
    }

    pub(crate) fn build_state(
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
            require_params_field: self.require_params_field,
            require_object_params: self.require_object_params,
            auth_before_parse: self.auth_before_parse,
            strict_single: self.strict_single.clone(),
            protocol_error_formatter: self.protocol_error_formatter.clone(),
            procedure_fallback: self.procedure_fallback,
            error_formatter,
            aliases: self.aliases.clone(),
            prefix_mappings,
            authenticator: self.authenticator.clone(),
            dispatcher: self.dispatcher.clone(),
            method_handlers: self.method_handlers.clone(),
            resource_metadata_url: self.resource_metadata_url.clone(),
            event_hook: self.event_hook.clone(),
        })
    }

    pub(crate) fn build_axum_router(
        &self,
        error_formatter: Option<kxed_core::SharedErrorFormatter>,
    ) -> PluginResult<Router> {
        self.validate()?;
        let state = self.build_state(error_formatter);
        Ok(Router::new()
            .route(&self.path, post(protocol::handle))
            .with_state(state))
    }

    /// 构造独立 Axum `Router`，供 `App::http_listener` 或 `PluginRun::register_http_listener` 挂载。
    pub fn into_router(self) -> PluginResult<Router> {
        self.build_axum_router(None)
    }

    /// 构造独立 HTTP 监听服务 `HttpListenerService`，可直接链式追加 `with_bind_addr`、`with_loopback_only`、`with_max_body_bytes` 与 `with_bind_policy`；
    /// 若本构建器显式调用过 `with_max_body_bytes`，自动同步到返回的 `HttpListenerService`。
    pub fn into_listener_service(self) -> PluginResult<HttpListenerService> {
        let explicit_limit = self.explicit_max_body_bytes();
        let router = self.into_router()?;
        let service = HttpListenerService::new(router);
        Ok(match explicit_limit {
            Some(limit) => service.with_max_body_bytes(limit),
            None => service,
        })
    }
}
