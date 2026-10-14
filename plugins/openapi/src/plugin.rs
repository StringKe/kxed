use crate::document::{build, RouteDocs};
use crate::page::{init_script_path, router, scalar_script_path};
use crate::OpenApiConfig;
use axum::body::Bytes;
use axum::http::Method;
use kxed_core::command::RouteInfo;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginError, PluginResult, PluginRun, ProcessLocalProbe,
};
use kxed_core::ConfigRepository;
use utoipa::openapi::OpenApi;

/// 生成 OpenAPI 3.1 文档并挂到 `openapi.path`，设了 `openapi.docs_path` 时另挂 API 参考页。
/// 路由来自应用经 `Router::api(routes!(..))` 的登记，`with_document` 附加的文档提供安全方案、标签与其余路径。
#[derive(Default)]
pub struct OpenApiPlugin {
    extra: Option<OpenApi>,
}

impl OpenApiPlugin {
    pub fn new() -> Self {
        Self::default()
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
}

impl Plugin for OpenApiPlugin {
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<OpenApiConfig>().map(drop)
    }

    fn routes(&self, config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        let config = config.config::<OpenApiConfig>()?;
        let mut routes = vec![RouteInfo::http([Method::GET], config.path.as_str())];
        if let Some(docs) = &config.docs_path {
            routes.push(RouteInfo::http([Method::GET], docs.as_str()));
            routes.push(RouteInfo::http([Method::GET], init_script_path(docs)));
            routes.push(RouteInfo::http([Method::GET], scalar_script_path(docs)));
        }
        Ok(routes)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<OpenApiConfig>()?;
        let routes = ctx.app_state().get::<RouteDocs>();
        let document = build(&config, routes.as_deref(), self.extra.as_ref());
        let json = serde_json::to_vec(&document)
            .map_err(|error| PluginError::message(format!("openapi: {error}")))?;
        let mounted = router(&config, Bytes::from(json));
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            graphs.merge_main(mounted)
        })
    }
}
