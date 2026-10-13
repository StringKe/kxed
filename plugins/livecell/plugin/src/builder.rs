//! `LivecellPlugin` 的构造与链式配置；lifecycle 实现在 crate 根。

use crate::{
    Catalog, Layout, LiveComponent, LivecellAppCtx, LivecellLimits, LivecellPlugin,
    LivecellRuntime, MountError, NotificationRenderer, TopicAuthorizer, UploadHandler,
};
use axum::http::Method;
use kxed_core::command::RouteInfo;

const DEFAULT_ENDPOINT: &str = "/_livecell";

impl LivecellPlugin {
    pub fn new() -> Self {
        Self::with_runtime(LivecellRuntime::default())
    }

    /// 按给定的 page、连接与上传上限构造；上限不合法时返回原因。
    pub fn limits(limits: LivecellLimits) -> Result<Self, String> {
        Ok(Self::with_runtime(LivecellRuntime::try_new(limits)?))
    }

    /// 开了 `sdui` 时缺省装 SDUI 的通知渲染器，页面资产里已带它的样式；之后链式调用的 `notification_renderer` 覆盖它。
    fn with_runtime(runtime: LivecellRuntime) -> Self {
        #[cfg(feature = "sdui")]
        runtime.notification_renderer(kxed_livecell_sdui::notification_renderer());
        Self {
            endpoint: DEFAULT_ENDPOINT.to_string(),
            runtime,
            layout: Layout::new(),
            catalog: None,
            app: LivecellAppCtx::default(),
            #[cfg(feature = "upload-object-store")]
            object_store_uploads: false,
        }
    }

    /// 文案目录。build 期与 `livecell.i18n.*` 一起装入 runtime，`supported` 的每一项都要在目录里。
    pub fn catalog(mut self, catalog: Catalog) -> Self {
        self.catalog = Some(catalog);
        self
    }

    /// 用 `ObjectStorePlugin` 提供的存储建 `ObjectStoreUploads` 作为 UploadHandler，并放进 AppState
    /// 供业务读取与签名下载；没有注册 `ObjectStorePlugin` 或 `livecell.uploads.prefix` 非法时启动失败。
    #[cfg(feature = "upload-object-store")]
    #[cfg_attr(docsrs, doc(cfg(feature = "upload-object-store")))]
    pub fn object_store_uploads(mut self) -> Self {
        self.object_store_uploads = true;
        self
    }

    pub fn endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = endpoint.into();
        self.layout = self.layout.endpoint(self.endpoint.clone());
        self
    }

    pub fn layout(mut self, layout: Layout) -> Self {
        self.layout = layout.endpoint(self.endpoint.clone());
        self
    }

    pub fn notification_renderer(self, renderer: NotificationRenderer) -> Self {
        self.runtime.notification_renderer(renderer);
        self
    }

    pub fn topic_authorizer(self, authorizer: TopicAuthorizer) -> Self {
        self.runtime.topic_authorizer(authorizer);
        self
    }

    pub fn upload_handler(self, handler: UploadHandler) -> Self {
        self.runtime.upload_handler(handler);
        self
    }

    pub fn page<C, F>(self, path: impl Into<String>, factory: F) -> Result<Self, MountError>
    where
        C: LiveComponent,
        F: Fn() -> C + Send + Sync + 'static,
    {
        self.runtime.page(path, factory)?;
        Ok(self)
    }

    pub fn runtime(&self) -> LivecellRuntime {
        self.runtime.clone()
    }

    /// 交给页面组件与 Resource service 的 `AppCtx` 句柄：start 之后才可用，页面动作经它提交 Task、
    /// 发布 Event、调用 Resident 与 push。
    pub fn app_ctx(&self) -> LivecellAppCtx {
        self.app.clone()
    }

    /// build 与 start 里挂上的全部路由，供 `routes` 命令列出；端点与页面路径都来自构造参数，不在配置里。
    pub(crate) fn route_table(&self) -> Vec<RouteInfo> {
        let endpoint = self.endpoint.trim_end_matches('/');
        let query = Method::from_bytes(b"QUERY").expect("QUERY is a valid method token");
        let mut routes = vec![
            RouteInfo::ws(endpoint),
            RouteInfo::http([Method::POST, query], endpoint),
            RouteInfo::http([Method::POST], format!("{endpoint}/upload")),
            RouteInfo::http([Method::POST], format!("{endpoint}/locale")),
            RouteInfo::http([Method::GET], format!("{endpoint}/runtime.js")),
            RouteInfo::http([Method::GET], format!("{endpoint}/style.css")),
            RouteInfo::http([Method::GET], format!("{endpoint}/assets/{{*asset}}")),
        ];
        routes.extend(
            self.runtime
                .paths()
                .into_iter()
                .map(|path| RouteInfo::http([Method::GET], path)),
        );
        routes
    }
}

impl Default for LivecellPlugin {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use crate::LivecellPlugin;
    use kxed_core::command::RouteKind;

    #[test]
    fn the_route_table_follows_a_custom_endpoint() {
        let routes = LivecellPlugin::new().endpoint("/live").route_table();
        let paths: Vec<(&str, RouteKind)> = routes
            .iter()
            .map(|route| (route.path.as_str(), route.kind))
            .collect();
        assert_eq!(
            paths,
            [
                ("/live", RouteKind::Ws),
                ("/live", RouteKind::Http),
                ("/live/upload", RouteKind::Http),
                ("/live/locale", RouteKind::Http),
                ("/live/runtime.js", RouteKind::Http),
                ("/live/style.css", RouteKind::Http),
                ("/live/assets/{*asset}", RouteKind::Http),
            ]
        );
        assert_eq!(routes[1].methods[1].as_str(), "QUERY");
    }
}
