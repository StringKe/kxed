use crate::openapi::config::validate_route_path;
use crate::openapi::document::{RouteDocs, build};
use crate::openapi::page::{init_script_path, router, scalar_script_path};
use crate::openapi::{OpenApiConfig, procedures};
use axum::body::Bytes;
use axum::http::Method;
use kxed_core::ConfigRepository;
use kxed_core::command::RouteInfo;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use kxed_runtime::procedure::RpcEndpoint;
use std::sync::{Arc, PoisonError, RwLock};
use utoipa::openapi::OpenApi;

/// 生成 OpenAPI 3.1 文档并挂到 `openapi.path`，设了 `openapi.docs_path` 时另挂 API 参考页。
/// 路由来自应用经 `Router::api(routes!(..))` 的登记，`with_document` 附加的文档提供安全方案、标签与其余路径。
#[derive(Default)]
pub struct OpenApiPlugin {
    extra: Option<OpenApi>,
    error_schema: Option<ErrorSchemaOverride>,
    public: Option<bool>,
    asyncapi_path: Option<Option<String>>,
    document_slot: Option<Arc<RwLock<Bytes>>>,
}

struct ErrorSchemaOverride {
    root: serde_json::Value,
    nested: Vec<(String, serde_json::Value)>,
}

impl OpenApiPlugin {
    /// 创建默认 OpenAPI 文档插件实例。
    pub fn new() -> Self {
        Self::default()
    }

    /// 覆写生成的 OpenAPI 文档中 `components.schemas.AppErr` 的 schema，与自定义 [`kxed_core::ErrorFormatter`] 保持同源。
    #[must_use]
    pub fn with_error_schema<T: utoipa::ToSchema + utoipa::PartialSchema>(mut self) -> Self {
        let root = serde_json::to_value(T::schema()).unwrap_or(serde_json::Value::Null);
        let mut collected = Vec::new();
        T::schemas(&mut collected);
        let nested = collected
            .into_iter()
            .filter_map(|(name, schema)| serde_json::to_value(schema).ok().map(|val| (name, val)))
            .collect();
        self.error_schema = Some(ErrorSchemaOverride { root, nested });
        self
    }

    /// 并入 `#[derive(utoipa::OpenApi)]` 生成的文档，例如声明 bearer 安全方案；`info` 仍取配置。多次调用依次并入。
    #[must_use]
    pub fn with_document(mut self, document: OpenApi) -> Self {
        match &mut self.extra {
            Some(extra) => extra.merge(document),
            None => self.extra = Some(document),
        }
        self
    }

    /// 显式控制是否将 OpenAPI / AsyncAPI / 参考页 `GET` 路径登记到 `AnonymousPaths`（覆写 `openapi.public`）。
    #[must_use]
    pub fn with_public(mut self, public: bool) -> Self {
        self.public = Some(public);
        self
    }

    /// 覆盖 AsyncAPI 文档 JSON 的挂载路径（例如 `"/api/asyncapi.json"`）。
    #[must_use]
    pub fn with_asyncapi_path(mut self, path: impl Into<String>) -> Self {
        let raw = path.into();
        let trimmed = raw.trim();
        self.asyncapi_path = Some((!trimmed.is_empty()).then(|| trimmed.to_owned()));
        self
    }

    /// 关闭 `/asyncapi.json` 端点挂载（覆写 `openapi.asyncapi_path`）。
    #[must_use]
    pub fn without_asyncapi(mut self) -> Self {
        self.asyncapi_path = Some(None);
        self
    }

    #[cfg(feature = "auth")]
    fn effective_public(&self, config: &OpenApiConfig) -> bool {
        self.public.unwrap_or(config.public)
    }

    fn effective_asyncapi_path<'a>(&'a self, config: &'a OpenApiConfig) -> Option<&'a str> {
        match &self.asyncapi_path {
            Some(overridden) => overridden.as_deref(),
            None => config.effective_asyncapi_path(),
        }
    }

    fn validate_effective(&self, config: &OpenApiConfig) -> PluginResult {
        if let Some(asyncapi) = self.effective_asyncapi_path(config) {
            validate_route_path("asyncapi_path", asyncapi)
                .map_err(|error| PluginError::config(error.to_string()))?;
            if asyncapi == config.path {
                return Err(PluginError::config(
                    "openapi: asyncapi_path must differ from path",
                ));
            }
            if config.docs_path.as_deref() == Some(asyncapi) {
                return Err(PluginError::config(
                    "openapi: asyncapi_path must differ from docs_path",
                ));
            }
        }
        Ok(())
    }

    #[cfg(feature = "auth")]
    fn public_get_paths(&self, config: &OpenApiConfig) -> Vec<String> {
        let mut paths = vec![config.path.clone()];
        if let Some(asyncapi) = self.effective_asyncapi_path(config) {
            paths.push(asyncapi.to_owned());
        }
        if let Some(docs) = &config.docs_path {
            paths.push(docs.clone());
            paths.push(init_script_path(docs));
            paths.push(scalar_script_path(docs));
        }
        paths
    }

    fn render_document(
        &self,
        ctx: &PluginRun,
        config: &OpenApiConfig,
        include_procedures: bool,
    ) -> PluginResult<Bytes> {
        let routes = ctx.app_state().get::<RouteDocs>();
        let document = build(config, routes.as_deref(), self.extra.as_ref());
        let mut document = serde_json::to_value(&document)
            .map_err(|error| PluginError::message(format!("openapi: {error}")))?;
        if include_procedures {
            let rpc_active = ctx.app_state().get::<RpcEndpoint>().is_some();
            let projected = if rpc_active || kxed_runtime::procedure::has_user_external_procedures()
            {
                procedures::project(&mut document)
                    .map_err(|error| PluginError::message(format!("openapi: {error}")))?
            } else {
                0
            };
            if projected > 0 && !rpc_active {
                tracing::warn!(
                    procedures = projected,
                    "the OpenAPI document lists procedures but ProcedurePlugin is not active; register ProcedurePlugin in standalone PluginHarness tests"
                );
            }
        }
        if let Some(override_schema) = &self.error_schema {
            apply_error_schema(&mut document, override_schema);
        }
        serde_json::to_vec(&document)
            .map(Bytes::from)
            .map_err(|error| PluginError::message(format!("openapi: {error}")))
    }
}

impl Plugin for OpenApiPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.after_capability::<kxed_runtime::procedure::ProcedureCapability>();
        #[cfg(feature = "auth")]
        declaration.after_capability::<crate::auth::AuthCapability>();
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<OpenApiConfig>().map(drop)
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<OpenApiConfig>()?;
        self.validate_effective(&config)?;
        #[cfg(feature = "auth")]
        if self.effective_public(&config) && probe.is_registered::<crate::auth::AuthPlugin>() {
            let auth = probe.config::<crate::auth::AuthConfig>()?;
            if let Some(conflict) = self
                .public_get_paths(&config)
                .into_iter()
                .find(|path| auth.required_paths.contains(path))
            {
                return Err(PluginError::config(format!(
                    "path {conflict} is registered as anonymous/passthrough by a plugin and also listed in auth.required_paths: remove it from auth.required_paths"
                )));
            }
        }
        Ok(())
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let config = ctx.config::<OpenApiConfig>()?;
        self.validate_effective(&config)?;
        #[cfg(feature = "auth")]
        if self.effective_public(&config) {
            if let Some(registry) = ctx.app_state().get::<crate::auth::AnonymousPaths>() {
                for path in self.public_get_paths(&config) {
                    registry.register_method_exact(Method::GET, &path)?;
                }
            }
        }
        Ok(())
    }

    fn routes(&self, config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        let config = config.config::<OpenApiConfig>()?;
        let mut routes = vec![RouteInfo::http([Method::GET], config.path.as_str())];
        if let Some(asyncapi) = self.effective_asyncapi_path(&config) {
            routes.push(RouteInfo::http([Method::GET], asyncapi));
        }
        if let Some(docs) = &config.docs_path {
            routes.push(RouteInfo::http([Method::GET], docs.as_str()));
            routes.push(RouteInfo::http([Method::GET], init_script_path(docs)));
            routes.push(RouteInfo::http([Method::GET], scalar_script_path(docs)));
        }
        Ok(routes)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<OpenApiConfig>()?;
        self.validate_effective(&config)?;
        // `start` 先挂载路由与初始占位文档；最终含 procedure 投影的文档在 `ready` 阶段（`ProcedurePlugin` 启动后）构建，消除启动序依赖。
        let initial = self.render_document(&ctx, &config, false)?;
        let slot = Arc::new(RwLock::new(initial));
        self.document_slot = Some(Arc::clone(&slot));

        let mut mounted = router(&config, slot);
        if let Some(asyncapi_path) = self.effective_asyncapi_path(&config) {
            let asyncapi = crate::openapi::asyncapi::build(&config.version)
                .map_err(|error| PluginError::message(format!("asyncapi: {error}")))?;
            let asyncapi = Bytes::from(
                serde_json::to_vec(&asyncapi)
                    .map_err(|error| PluginError::message(format!("asyncapi: {error}")))?,
            );
            let push = axum::Router::new().route(
                asyncapi_path,
                axum::routing::get(move || {
                    let body = asyncapi.clone();
                    async move {
                        (
                            [(axum::http::header::CONTENT_TYPE, "application/json")],
                            body,
                        )
                    }
                }),
            );
            mounted = mounted.merge(push);
        }
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            graphs.merge_main(mounted)
        })
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let Some(slot) = &self.document_slot else {
            return Ok(());
        };
        let config = ctx.config::<OpenApiConfig>()?;
        let final_doc = self.render_document(&ctx, &config, true)?;
        *slot.write().unwrap_or_else(PoisonError::into_inner) = final_doc;
        Ok(())
    }
}

fn apply_error_schema(document: &mut serde_json::Value, override_schema: &ErrorSchemaOverride) {
    let Some(root) = document.as_object_mut() else {
        return;
    };
    let components = root
        .entry("components")
        .or_insert_with(|| serde_json::json!({}));
    let Some(components) = components.as_object_mut() else {
        return;
    };
    let schemas = components
        .entry("schemas")
        .or_insert_with(|| serde_json::json!({}));
    let Some(schemas) = schemas.as_object_mut() else {
        return;
    };
    for (name, schema) in &override_schema.nested {
        schemas.insert(name.clone(), schema.clone());
    }
    schemas.insert("AppErr".to_owned(), override_schema.root.clone());
}
