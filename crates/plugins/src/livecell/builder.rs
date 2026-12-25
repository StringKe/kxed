//! `LivecellPlugin` 的构造与链式配置；lifecycle 实现在 crate 根。

use crate::livecell::{
    Catalog, I18nError, Layout, LiveComponent, LivecellAppCtx, LivecellLimits, LivecellPlugin,
    LivecellRuntime, MountError, NotificationRenderer, UploadHandler,
};
use kxed_core::command::RouteInfo;
use kxed_core::http::Method;

const DEFAULT_ENDPOINT: &str = "/_livecell";
const DEFAULT_CACHE_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(300);

impl LivecellPlugin {
    pub fn new() -> Self {
        Self::from_runtime(LivecellRuntime::default())
    }

    /// 按给定的 page、连接与上传上限构造；上限不合法时返回原因。
    pub fn with_limits(limits: LivecellLimits) -> Result<Self, String> {
        Ok(Self::from_runtime(LivecellRuntime::with_limits(limits)?))
    }

    /// 开了 `sdui` 时缺省装 SDUI 的通知渲染器，页面资产里已带它的样式；之后链式调用的 `with_notification_renderer` 覆盖它。
    fn from_runtime(runtime: LivecellRuntime) -> Self {
        #[cfg(feature = "livecell-sdui")]
        runtime.set_notification_renderer(kxed_livecell::sdui::notification_renderer());
        Self {
            endpoint: DEFAULT_ENDPOINT.to_string(),
            hosts: Vec::new(),
            runtime,
            layout: Layout::new(),
            catalog: None,
            app: LivecellAppCtx::default(),
            cache_max_age: DEFAULT_CACHE_MAX_AGE,
            #[cfg(feature = "livecell-object-store")]
            object_store_uploads: false,
        }
    }

    /// 整份替换 runtime 目录，不预装组件库内置文案：不开 `sdui` 的应用交自己的目录，或要自己组装目录时用它。
    /// build 期与 `i18n.default_locale`、`i18n.supported` 一起装入 runtime，`supported` 的每一项都要在目录里。
    pub fn with_catalog(mut self, catalog: Catalog) -> Self {
        self.catalog = Some(catalog);
        self
    }

    /// 应用文案的唯一接线：目录由组件库内置文案（开了 `fly` 时含 Fly）加上 `messages` 的源表组成，同名 key 由应用条目替换，render 里的 `ctx.t` 与 render 外的 `messages` 取同一份；与 `with_catalog` 二选一，后调用的生效。
    /// 只用内置文案时两者都不写，开了 `sdui` 的 plugin 缺省装内置 `en`、`hi` 与 `zh-CN`。
    #[cfg(feature = "livecell-sdui")]
    #[cfg_attr(docsrs, doc(cfg(feature = "livecell-sdui")))]
    pub fn with_messages(
        self,
        messages: &kxed_livecell::sdui::i18n::Builtin,
    ) -> Result<Self, I18nError> {
        let catalog = component_catalog()?
            .override_sources(&messages.sources())?
            .build();
        Ok(self.with_catalog(catalog))
    }

    /// 用 `ObjectStorePlugin` 提供的存储建 `ObjectStoreUploads` 作为 UploadHandler，并放进 AppState 供业务读取与签名下载；没有注册 `ObjectStorePlugin` 或 `livecell.uploads.prefix` 非法时启动失败。
    #[cfg(feature = "livecell-object-store")]
    #[cfg_attr(docsrs, doc(cfg(feature = "livecell-object-store")))]
    pub fn with_object_store_uploads(mut self) -> Self {
        self.object_store_uploads = true;
        self
    }

    pub fn with_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = endpoint.into();
        self.layout = self.layout.with_endpoint(self.endpoint.clone());
        self.runtime.set_asset_endpoint(&self.endpoint);
        self
    }

    /// 将 Livecell 的 HTTP 路由限定在指定域名下（不区分大小写，入站自动剥离合法 `:port` 与尾点），
    /// 命中域名时优先匹配 Livecell 路由，未命中路径回退到主路由；可重复调用或使用 [`Self::with_hosts`] 追加多个后台域名。
    /// 未调用时保持全局挂载。
    pub fn with_host(mut self, host: impl Into<String>) -> Self {
        self.hosts.push(host.into());
        self
    }

    /// 将 Livecell 的 HTTP 路由限定在多个指定域名下（如生产后台域与本地 `127.0.0.1`/`localhost`），
    /// 命中任一域名时优先匹配 Livecell 路由，未命中路径（如 `/admin*` 301、`/api/*` 与应用自有路由）回退到主路由。
    pub fn with_hosts<I, S>(mut self, hosts: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.hosts.extend(hosts.into_iter().map(Into::into));
        self
    }

    pub(crate) fn admin_hosts(&self) -> Result<super::http::AdminHosts, String> {
        let hosts = self
            .hosts
            .iter()
            .map(|host| super::http::normalize_host(host))
            .collect::<Result<_, _>>()?;
        Ok(super::http::AdminHosts::new(hosts))
    }

    pub fn with_layout(mut self, layout: Layout) -> Self {
        self.layout = layout.with_endpoint(self.endpoint.clone());
        self
    }

    pub fn with_notification_renderer(self, renderer: NotificationRenderer) -> Self {
        self.runtime.set_notification_renderer(renderer);
        self
    }

    pub fn with_upload_handler(self, handler: UploadHandler) -> Self {
        self.runtime.set_upload_handler(handler);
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

    /// 声明可缓存的匿名首屏，合同见 `LivecellRuntime::mount_cacheable`：GET 回 `Cache-Control: public` 与 `ETag`，不挂 page、不发 session cookie；页面交互部分在读者首次交互时由 runtime 建立会话并挂载，之后与普通页面一致。
    /// 只给不含按会话或用户变化内容的页面用，后台与需要登录的页面用 `page`。
    pub fn cacheable_page<C, F>(
        self,
        path: impl Into<String>,
        factory: F,
    ) -> Result<Self, MountError>
    where
        C: LiveComponent,
        F: Fn() -> C + Send + Sync + 'static,
    {
        self.runtime.cacheable_page(path, factory)?;
        Ok(self)
    }

    /// 可缓存首屏的 `Cache-Control: max-age`，缺省 5 分钟；过期后浏览器与 CDN 用 `ETag` 条件请求确认，内容不变回 304。
    pub fn with_cache_max_age(mut self, max_age: std::time::Duration) -> Self {
        self.cache_max_age = max_age;
        self
    }

    pub fn runtime(&self) -> LivecellRuntime {
        self.runtime.clone()
    }

    /// 交给页面组件与 Resource service 的 `AppCtx` 句柄：start 之后才可用，页面动作经它提交 Task、发布 Event、调用 Resident 与 push。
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
            RouteInfo::http([Method::GET], format!("{endpoint}/stream")).long_lived(),
            RouteInfo::http([Method::POST], format!("{endpoint}/stream/rebind")),
            RouteInfo::http([Method::POST], format!("{endpoint}/upload")),
            RouteInfo::http([Method::POST], format!("{endpoint}/upload/import")),
            RouteInfo::http([Method::POST], format!("{endpoint}/locale")),
            RouteInfo::http([Method::GET], format!("{endpoint}/runtime.js")),
            RouteInfo::http([Method::GET], format!("{endpoint}/style.css")),
            RouteInfo::http([Method::GET], format!("{endpoint}/assets/{{*asset}}")),
        ];
        #[cfg(feature = "livecell-object-store")]
        routes.extend([
            RouteInfo::http([Method::POST], format!("{endpoint}/upload/direct")),
            RouteInfo::http([Method::POST], format!("{endpoint}/upload/direct/complete")),
        ]);
        routes.extend(
            self.runtime
                .paths()
                .into_iter()
                .map(|path| RouteInfo::http([Method::GET], path)),
        );
        routes
    }
}

#[cfg(feature = "livecell-fly")]
fn component_catalog() -> Result<kxed_livecell::CatalogBuilder, I18nError> {
    kxed_livecell::fly::i18n::catalog_builder()
}

#[cfg(all(feature = "livecell-sdui", not(feature = "livecell-fly")))]
fn component_catalog() -> Result<kxed_livecell::CatalogBuilder, I18nError> {
    kxed_livecell::sdui::i18n::catalog_builder()
}

/// 没有调用 `with_messages` 或 `with_catalog` 时装入的目录：开了 `sdui` 是组件库内置文案，否则为空。
#[cfg(feature = "livecell-sdui")]
pub(crate) fn default_catalog() -> Result<Catalog, I18nError> {
    Ok(component_catalog()?.build())
}

#[cfg(not(feature = "livecell-sdui"))]
pub(crate) fn default_catalog() -> Result<Catalog, I18nError> {
    Ok(Catalog::empty())
}

/// 预检与 build 共用同一份报错，缺目录时写出补齐的接线。
pub(crate) fn i18n_setup_error(error: I18nError) -> String {
    if matches!(error, I18nError::MissingCatalog(_)) {
        return format!(
            "livecell: i18n.supported: {error}; add its FTL with LivecellPlugin::with_messages, or put it in the catalog given to with_catalog"
        );
    }
    format!("livecell: i18n: {error}")
}

impl Default for LivecellPlugin {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use crate::livecell::LivecellPlugin;
    use kxed_core::command::RouteKind;

    #[test]
    fn the_route_table_follows_a_custom_endpoint() {
        let routes = LivecellPlugin::new().with_endpoint("/live").route_table();
        let paths: Vec<(&str, RouteKind)> = routes
            .iter()
            .map(|route| (route.path.as_str(), route.kind))
            .collect();
        let mut expected = vec![
            ("/live", RouteKind::Ws),
            ("/live", RouteKind::Http),
            ("/live/stream", RouteKind::Http),
            ("/live/stream/rebind", RouteKind::Http),
            ("/live/upload", RouteKind::Http),
            ("/live/upload/import", RouteKind::Http),
            ("/live/locale", RouteKind::Http),
            ("/live/runtime.js", RouteKind::Http),
            ("/live/style.css", RouteKind::Http),
            ("/live/assets/{*asset}", RouteKind::Http),
        ];
        // 直传端点随 feature 编入即挂上，与是否调用 `with_object_store_uploads()` 无关：没有存储时它们回 500。
        if cfg!(feature = "livecell-object-store") {
            expected.extend([
                ("/live/upload/direct", RouteKind::Http),
                ("/live/upload/direct/complete", RouteKind::Http),
            ]);
        }
        assert_eq!(paths, expected);
        assert_eq!(routes[1].methods[1].as_str(), "QUERY");
    }
}
