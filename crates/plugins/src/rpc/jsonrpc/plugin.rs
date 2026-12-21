//! `JsonRpcPlugin` 插件配置、方法别名与前缀映射，以及主路由或独立监听挂载。

use super::events::JsonRpcEventHook;
use super::flexible::{JsonRpcAuthenticator, JsonRpcCallCtx, JsonRpcDispatcher};
use super::router::JsonRpcRouter;
pub(crate) use super::state::JsonRpcState;
use super::strict::{JsonRpcProtocolErrorFormatter, JsonRpcStrictSingleOptions};
use super::types::JsonRpcError;
use axum::http::Method;
use kxed_core::command::RouteInfo;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun,
};
use kxed_core::{ConfigRepository, HttpListenerBindPolicy, HttpListenerService};
use kxed_runtime::procedure::ProcedureTransportEndpoint;
use serde_json::Value;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;

#[derive(Clone, Debug)]
struct DedicatedListener {
    name: String,
    bind: Option<SocketAddr>,
    loopback_only: bool,
    bind_policy: HttpListenerBindPolicy,
}

/// `JsonRpcPlugin::new()` 默认挂主路由 `POST /jsonrpc`，将对外非流式 procedure 导出为标准 JSON-RPC 2.0 端点；
/// 通过 [`Self::with_dedicated_listener`] 或 [`Self::with_loopback_listener`] 可改为挂到独立 HTTP 监听而不挂主路由。
pub struct JsonRpcPlugin {
    router: JsonRpcRouter,
    dedicated: Option<DedicatedListener>,
}

impl Default for JsonRpcPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl JsonRpcPlugin {
    /// 创建挂载在默认路径 `/jsonrpc`、批量上限 32 条的 JSON-RPC 2.0 插件实例（默认开启 Procedure 回退）。
    pub fn new() -> Self {
        Self {
            router: JsonRpcRouter::new().with_procedure_fallback(true),
            dedicated: None,
        }
    }

    /// 从已配置的 [`JsonRpcRouter`] 包装成插件实例（保留其 `procedure_fallback` 与严格单请求配置）。
    pub fn from_router(router: JsonRpcRouter) -> Self {
        Self {
            router,
            dedicated: None,
        }
    }

    /// 覆盖挂载路径，默认 `/jsonrpc`；必须以 `/` 开头、不以 `/` 结尾。
    #[must_use]
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.router = self.router.with_path(path);
        self
    }
    /// 设置批量请求允许的最大条目数，默认 32；必须大于 0。
    #[must_use]
    pub fn with_max_batch_size(mut self, max_batch_size: usize) -> Self {
        self.router = self.router.with_max_batch_size(max_batch_size);
        self
    }
    /// 设置单次 HTTP 请求体字节上限，默认 1 MiB；必须大于 0。
    #[must_use]
    pub fn with_max_body_bytes(mut self, max_body_bytes: usize) -> Self {
        self.router = self.router.with_max_body_bytes(max_body_bytes);
        self
    }
    /// 开关批量数组请求支持（默认 `true`）；设为 `false` 时数组请求直接返回 `-32600 Invalid Request`。
    #[must_use]
    pub fn with_batch_enabled(mut self, enabled: bool) -> Self {
        self.router = self.router.with_batch_enabled(enabled);
        self
    }
    /// 开关无 `id` 的 Notification 请求支持（默认 `true`）；设为 `false` 时拒绝无 `id` 请求并返回 `-32600`。
    #[must_use]
    pub fn with_notifications_enabled(mut self, enabled: bool) -> Self {
        self.router = self.router.with_notifications_enabled(enabled);
        self
    }
    /// 是否强制要求请求对象显式包含 `params` 字段（默认 `false`）；开启后省略 `params` 字段返回 `-32600 Invalid Request`，显式 `params: null`、对象或数组可继续通过。
    #[must_use]
    pub fn with_require_params_field(mut self, required: bool) -> Self {
        self.router = self.router.with_require_params_field(required);
        self
    }
    /// 是否强制要求 `params` 必须是 JSON 对象（默认 `false`）；开启后缺失或非对象参数返回 `-32602`。
    #[must_use]
    pub fn with_require_object_params(mut self, required: bool) -> Self {
        self.router = self.router.with_require_object_params(required);
        self
    }

    /// 按需启用严格单请求模式：自动禁用批量数组与无 `id` 通知，并按选项启用字符串 `id`、未知/重复字段、必传 `params` 字段与先鉴权后解析约束。
    #[must_use]
    pub fn with_strict_single(mut self, options: JsonRpcStrictSingleOptions) -> Self {
        self.router = self.router.with_strict_single(options);
        self
    }

    /// 开关是否在读取和解析请求体 JSON 之前先执行鉴权（默认 `false`）。
    #[must_use]
    pub fn with_auth_before_parse(mut self, enabled: bool) -> Self {
        self.router = self.router.with_auth_before_parse(enabled);
        self
    }

    /// 开关未命中自定义处理器时是否回退到全局 Procedure 注册表（默认 `true`）。
    #[must_use]
    pub fn with_procedure_fallback(mut self, enabled: bool) -> Self {
        self.router = self.router.with_procedure_fallback(enabled);
        self
    }

    /// 注册自定义协议错误格式化器，按需覆写 `-32700`/`-32600`/`-32602` 等协议错误的 HTTP 状态码或响应体。
    #[must_use]
    pub fn with_protocol_error_formatter(
        mut self,
        formatter: Arc<dyn JsonRpcProtocolErrorFormatter>,
    ) -> Self {
        self.router = self.router.with_protocol_error_formatter(formatter);
        self
    }

    /// 注册自定义鉴权提取器，替代默认的 Bearer/Session 鉴权流程。
    #[must_use]
    pub fn with_authenticator(mut self, authenticator: Arc<dyn JsonRpcAuthenticator>) -> Self {
        self.router = self.router.with_authenticator(authenticator);
        self
    }

    /// 配置可选 RFC 9728 受保护资源元数据 URL；返回 HTTP 401 时自动附加 `WWW-Authenticate` 响应头。
    #[must_use]
    pub fn with_resource_metadata_url(mut self, url: impl Into<String>) -> Self {
        self.router = self.router.with_resource_metadata_url(url);
        self
    }

    /// 注册统一脱敏事件发射钩子（预留给宿主桥接 `EventEmitter` 或审计管线）。
    #[must_use]
    pub fn with_event_hook(mut self, hook: impl JsonRpcEventHook) -> Self {
        self.router = self.router.with_event_hook(hook);
        self
    }

    /// 注册共享引用形式的统一脱敏事件发射钩子。
    #[must_use]
    pub fn with_shared_event_hook(mut self, hook: Arc<dyn JsonRpcEventHook>) -> Self {
        self.router = self.router.with_shared_event_hook(hook);
        self
    }

    /// 注册非 Procedure 自定义分发器；返回 `NotHandled` 时按 `procedure_fallback` 决定是否回退 Procedure 注册表。
    #[must_use]
    pub fn with_dispatcher(mut self, dispatcher: Arc<dyn JsonRpcDispatcher>) -> Self {
        self.router = self.router.with_dispatcher(dispatcher);
        self
    }

    /// 按方法名直接注册非 Procedure 异步处理器，优先级高于 `with_dispatcher` 与 Procedure 注册表。
    #[must_use]
    pub fn with_method_handler<F, Fut>(mut self, method: impl Into<String>, handler: F) -> Self
    where
        F: Fn(JsonRpcCallCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Value, JsonRpcError>> + Send + 'static,
    {
        self.router = self.router.with_method_handler(method, handler);
        self
    }

    /// 注册精确方法名别名，将外部调用名 `alias` 映射到目标 `procedure` 名，便于兼容存量 RPC 命名。
    #[must_use]
    pub fn with_method_alias(
        mut self,
        alias: impl Into<String>,
        procedure: impl Into<String>,
    ) -> Self {
        self.router = self.router.with_method_alias(alias, procedure);
        self
    }

    /// 注册前缀映射，将以 `external_prefix` 开头的方法名改写为 `procedure_prefix` 开头（最长前缀优先）。
    #[must_use]
    pub fn with_prefix_mapping(
        mut self,
        external_prefix: impl Into<String>,
        procedure_prefix: impl Into<String>,
    ) -> Self {
        self.router = self
            .router
            .with_prefix_mapping(external_prefix, procedure_prefix);
        self
    }

    /// 改为挂载到独立具名 HTTP 监听（不挂主路由，也不出现在探针端口）；`bind` 为 `None` 时取 `server.http.listeners.<name>.bind`。
    #[must_use]
    pub fn with_dedicated_listener(
        mut self,
        name: impl Into<String>,
        bind: Option<SocketAddr>,
    ) -> Self {
        let (loopback_only, bind_policy) = self
            .dedicated
            .as_ref()
            .map(|listener| (listener.loopback_only, listener.bind_policy))
            .unwrap_or((false, HttpListenerBindPolicy::PublicEnabled));
        self.dedicated = Some(DedicatedListener {
            name: name.into(),
            bind,
            loopback_only,
            bind_policy,
        });
        self
    }

    /// 改为挂载到仅限回环地址的独立具名 HTTP 监听，非回环地址会在启动前被拒绝。
    #[must_use]
    pub fn with_loopback_listener(mut self, name: impl Into<String>, bind: SocketAddr) -> Self {
        let bind_policy = self
            .dedicated
            .as_ref()
            .map(|listener| listener.bind_policy)
            .unwrap_or(HttpListenerBindPolicy::PublicEnabled);
        self.dedicated = Some(DedicatedListener {
            name: name.into(),
            bind: Some(bind),
            loopback_only: true,
            bind_policy,
        });
        self
    }

    /// 为已配置的独立监听设置是否强制回环校验。
    #[must_use]
    pub fn with_loopback_only(mut self, loopback_only: bool) -> Self {
        if let Some(listener) = self.dedicated.as_mut() {
            listener.loopback_only = loopback_only;
        }
        self
    }

    /// 为已配置的独立监听设置绑定策略（控制 `public_enabled = false` 与 `server.role = worker` 下是否绑定）。
    #[must_use]
    pub fn with_bind_policy(mut self, policy: HttpListenerBindPolicy) -> Self {
        if let Some(listener) = self.dedicated.as_mut() {
            listener.bind_policy = policy;
        }
        self
    }

    /// 开关已配置的独立监听在 `public_enabled = false` 时是否仍绑定（须配合 `loopback_only = true` 与回环地址）。
    #[must_use]
    pub fn with_allow_when_public_disabled(mut self, allow: bool) -> Self {
        if let Some(listener) = self.dedicated.as_mut() {
            if allow {
                listener.bind_policy = HttpListenerBindPolicy::AllowWhenPublicDisabled;
            } else if listener.bind_policy == HttpListenerBindPolicy::AllowWhenPublicDisabled {
                listener.bind_policy = HttpListenerBindPolicy::PublicEnabled;
            }
        }
        self
    }

    /// 将已配置的独立监听限定为仅在 `server.role = worker` 角色下绑定的内部回环监听（自动开启 `loopback_only`）。
    #[must_use]
    pub fn with_worker_only(mut self) -> Self {
        if let Some(listener) = self.dedicated.as_mut() {
            listener.loopback_only = true;
            listener.bind_policy = HttpListenerBindPolicy::WorkerOnly;
        }
        self
    }

    fn validate(&self) -> PluginResult {
        self.router.validate()?;
        if let Some(listener) = &self.dedicated {
            if listener.bind_policy.requires_loopback() && !listener.loopback_only {
                return Err(PluginError::config(format!(
                    "jsonrpc dedicated listener `{}` allows binding without public connections or as worker_only, so it must set with_loopback_only(true)",
                    listener.name
                )));
            }
            if listener.loopback_only
                && listener
                    .bind
                    .is_some_and(|addr| !addr.ip().to_canonical().is_loopback())
            {
                return Err(PluginError::config(format!(
                    "jsonrpc dedicated listener `{}` requires a loopback bind address",
                    listener.name
                )));
            }
        }
        Ok(())
    }
}

impl Plugin for JsonRpcPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        if self.dedicated.is_none() {
            declaration.publish(ProcedureTransportEndpoint::exact_post(
                self.router.path().to_owned(),
            ));
        }
    }

    fn check_config(&self, _probe: &kxed_core::plugin::ProcessLocalProbe) -> PluginResult {
        self.validate()
    }

    fn routes(&self, _config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        if self.dedicated.is_some() {
            return Ok(Vec::new());
        }
        Ok(vec![RouteInfo::http([Method::POST], self.router.path())])
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        self.validate()?;
        let error_formatter = ctx
            .app_state()
            .get::<kxed_core::SharedErrorFormatter>()
            .map(|f| (*f).clone());
        let mounted = self.router.build_axum_router(error_formatter)?;
        if let Some(listener) = self.dedicated.clone() {
            let mut service = HttpListenerService::new(mounted)
                .with_loopback_only(listener.loopback_only)
                .with_bind_policy(listener.bind_policy);
            if let Some(bind) = listener.bind {
                service = service.with_bind_addr(bind);
            }
            if let Some(max_body_bytes) = self.router.explicit_max_body_bytes() {
                service = service.with_max_body_bytes(max_body_bytes);
            }
            return ctx.register_http_listener(listener.name, service);
        }
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            graphs.merge_main(mounted)
        })
    }
}
