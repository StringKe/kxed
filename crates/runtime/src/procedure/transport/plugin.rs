use super::{RpcConfig, document, http, rest, summary};
use crate::procedure::registry::{PluginBuiltinsGuard, public_list_with};
use crate::procedure::{
    Delivery, ProcedureLayers, RPC_CLIENT_PATH, RPC_WS_PATH, RecentAuthVerifier, RpcEndpoint,
    SharedReliablePush, has_user_external_procedures, procedures, rest_route_infos,
    validate_error_codes, verify_recent_auth,
};
use kxed_core::command::RouteInfo;
use kxed_core::http::Method;
use kxed_core::plugin::{
    CapabilityHint, HttpStage, Plugin, PluginBuild, PluginCapability, PluginDeclaration,
    PluginError, PluginId, PluginResult, PluginRun, PluginStop, ProcessLocalProbe,
};
use kxed_core::{AllowedOrigins, ConfigRepository, WsRoutes};
use std::sync::Arc;

/// 当前进程是否启用对外 procedure 传输（`/_rpc`、`/_rpc/ws` 与 REST 投影）。
pub fn has_external_transport(
    config: &RpcConfig,
    explicit_api_version: Option<u32>,
    plugin_builtins: bool,
) -> bool {
    has_user_external_procedures()
        || plugin_builtins
        || config.remote.is_some()
        || explicit_api_version.is_some()
}

/// 离线 `routes` 命令与 `Plugin::routes` 共用的路由表。
pub fn route_table(
    repository: &ConfigRepository,
    explicit_api_version: Option<u32>,
    plugin_builtins: bool,
) -> PluginResult<Vec<RouteInfo>> {
    let config = repository.config::<RpcConfig>()?;
    if !has_external_transport(&config, explicit_api_version, plugin_builtins) {
        return Ok(Vec::new());
    }
    let mut routes = rest_route_infos();
    routes.push(RouteInfo::http([Method::POST], "/_rpc/{name}"));
    routes.push(RouteInfo::http([Method::GET], "/_rpc/_describe"));
    routes.push(RouteInfo::http([Method::GET], RPC_CLIENT_PATH));
    routes.push(RouteInfo::ws(RPC_WS_PATH));
    Ok(routes)
}

/// 标记已注册 procedure 能力与 RPC 传输端点的插件契约，供 `OpenApiPlugin`、`WebSsrPlugin` 等插件面向能力排序依赖。
#[derive(Clone, Copy, Debug, Default)]
pub struct ProcedureCapability;

impl PluginCapability for ProcedureCapability {
    const HINT: Option<CapabilityHint> = Some(CapabilityHint::new("ProcedurePlugin", "procedure"));
}

/// 内置的 procedure 能力插件：核对入口层、近期认证、错误码表与 schema，并在存在对外 procedure 时挂载 REST、`/_rpc` 与 `/_rpc/ws`。
pub struct ProcedurePlugin {
    api_version: u32,
    explicit_api_version: Option<u32>,
    plugin_builtins: bool,
    after: Vec<PluginId>,
    builtins_guard: Option<PluginBuiltinsGuard>,
}

impl Default for ProcedurePlugin {
    fn default() -> Self {
        super::builtins::ensure_linked();
        Self {
            api_version: 1,
            explicit_api_version: None,
            plugin_builtins: false,
            after: Vec::new(),
            builtins_guard: None,
        }
    }
}

impl ProcedurePlugin {
    /// 创建默认 `api_version = 1` 的 procedure 能力插件实例。
    pub fn new() -> Self {
        Self::default()
    }

    /// 破坏性改动递增世代，新增字段不递增。客户端带生成时的世代，低于 `rpc.min_api_version` 时返回 426。
    #[must_use]
    pub fn with_api_version(mut self, version: u32) -> Self {
        self.api_version = version;
        self.explicit_api_version = Some(version);
        self
    }

    /// 显式启用依赖官方插件能力的内置 procedure（如 `AuthPlugin::with_accounts()` 或 `AccountApiPlugin` 对应的 `auth.login` 与 `auth.login_two_factor`），并一并挂载 `/_rpc`。
    #[must_use]
    pub fn with_plugin_builtins(mut self, enabled: bool) -> Self {
        self.plugin_builtins = enabled;
        self
    }

    /// 指定本插件必须在给定插件集合之后启动。
    #[must_use]
    pub fn with_after_plugins(mut self, after: Vec<PluginId>) -> Self {
        self.after = after;
        self
    }

    /// 返回当前服务端声明的 API 世代号。
    pub fn version(&self) -> u32 {
        self.api_version
    }

    #[cfg(feature = "procedure-client")]
    fn provide_router(&self, ctx: &mut PluginBuild) -> PluginResult {
        let config = ctx.config::<RpcConfig>()?;
        if config.remote.is_none() {
            return Ok(());
        }
        let router =
            super::RpcRouter::new(&config, self.api_version).map_err(PluginError::config)?;
        router.check_local().map_err(summary::startup_conflict)?;
        let router = ctx.provide(router)?;
        ctx.provide(crate::procedure::ProcedurePlacement(router))?;
        Ok(())
    }
}

impl Plugin for ProcedurePlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<ProcedureCapability>();
        for plugin in &self.after {
            dependencies.after_id(*plugin);
        }
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<RpcConfig>().map(drop)
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        if self.api_version == 0 {
            return Err(PluginError::config("rpc: api_version must be at least 1"));
        }
        let config = probe.config::<RpcConfig>()?;
        if config.remote.is_some() && cfg!(not(feature = "procedure-client")) {
            return Err(PluginError::config(
                "rpc.remote needs the `procedure-client` feature on `kxed` (or `procedure-client` on `kxed-runtime`)",
            ));
        }
        #[cfg(feature = "procedure-client")]
        if config.remote.is_some() {
            let router =
                super::RpcRouter::new(&config, self.api_version).map_err(PluginError::config)?;
            router.check_local().map_err(summary::startup_conflict)?;
        }
        validate_error_codes().map_err(PluginError::config)?;
        document::validate_with(self.plugin_builtins).map_err(PluginError::config)
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.register_trace_contributor(Arc::new(crate::business_trace::BusinessTraceContributor))?;
        let config = ctx.config::<RpcConfig>()?;
        self.builtins_guard = Some(PluginBuiltinsGuard::acquire(self.plugin_builtins));
        #[cfg(feature = "procedure-client")]
        self.provide_router(ctx)?;
        if !has_external_transport(&config, self.explicit_api_version, self.plugin_builtins) {
            return Ok(());
        }
        ctx.provide(RpcEndpoint {
            api_version: self.api_version,
        })?;
        if let Ok(ws_routes) = ctx.require_state::<WsRoutes>() {
            crate::procedure::ws::mount(&ws_routes)?;
        }
        for descriptor in public_list_with(self.plugin_builtins) {
            for path in document::wide_integers(descriptor) {
                tracing::warn!(
                    procedure = descriptor.name,
                    field = %path,
                    "this int64 field of the input or output has no maximum or one above 2^53, so a JavaScript client cannot represent every value exactly; write the value as a String when it can exceed 2^53"
                );
            }
        }
        Ok(())
    }

    fn routes(&self, config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        route_table(config, self.explicit_api_version, self.plugin_builtins)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let layers = ctx.require_state::<ProcedureLayers>().ok();
        ProcedureLayers::verify(layers.as_deref())?;
        let verifier = ctx.require_state::<Arc<dyn RecentAuthVerifier>>().is_ok();
        verify_recent_auth(verifier)?;
        validate_error_codes().map_err(PluginError::config)?;
        let reliable =
            procedures().any(|registration| registration.descriptor.delivery == Delivery::Reliable);
        if reliable && ctx.require_state::<SharedReliablePush>().is_err() {
            return Err(PluginError::config(
                "a `delivery = reliable` subscription needs the ReliablePush plugin; register `ReliablePushPlugin`",
            ));
        }
        let config = ctx.config::<RpcConfig>()?;
        let origins = ctx
            .require_state::<AllowedOrigins>()
            .map(|origins| origins.as_ref().clone())
            .unwrap_or_default();
        let active =
            has_external_transport(&config, self.explicit_api_version, self.plugin_builtins);
        if active {
            summary::log_startup(&config, self.plugin_builtins);
        }
        let state = http::state_for(
            self.api_version,
            config.as_ref().clone(),
            origins,
            self.plugin_builtins,
        );
        ctx.provide(state.clone())?;
        if !active {
            return Ok(());
        }
        let mounted = http::router(state.clone()).merge(rest::router(state));
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            graphs.merge_main(mounted)
        })
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        self.builtins_guard.take();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{ProcedureCapability, ProcedurePlugin};
    use crate::procedure::RpcEndpoint;
    use kxed_core::plugin::{Plugin, PluginBuild, PluginDeclaration, PluginManager, PluginResult};
    use std::sync::{Arc, Mutex};

    struct Consumer {
        seen_version: Arc<Mutex<Option<u32>>>,
    }

    impl Plugin for Consumer {
        fn declare(&self, dependencies: &mut PluginDeclaration) {
            dependencies.require_capability::<ProcedureCapability>();
        }

        fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
            let endpoint = ctx.require_state::<RpcEndpoint>()?;
            *self.seen_version.lock().unwrap() = Some(endpoint.api_version);
            Ok(())
        }
    }

    #[test]
    fn procedure_plugin_provides_capability_for_downstream_ordering() {
        let seen_version = Arc::new(Mutex::new(None));
        let mut manager = PluginManager::new();
        manager
            .provide(kxed_core::ConfigLoader::testing().load().unwrap())
            .unwrap();
        // 先注册消费方再注册 ProcedurePlugin，验证依赖图按 ProcedureCapability 排在 ProcedurePlugin 之后构建并读取 RpcEndpoint。
        manager
            .register(Consumer {
                seen_version: seen_version.clone(),
            })
            .unwrap();
        manager
            .register(ProcedurePlugin::new().with_api_version(2))
            .unwrap();
        manager.build().unwrap();
        assert_eq!(*seen_version.lock().unwrap(), Some(2));
    }
}
