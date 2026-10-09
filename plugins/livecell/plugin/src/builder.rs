//! `LivecellPlugin` 的构造与链式配置；lifecycle 实现在 crate 根。

use crate::{
    Catalog, Layout, LiveComponent, LivecellAppCtx, LivecellLimits, LivecellPlugin,
    LivecellRuntime, MountError, NotificationRenderer, TopicAuthorizer, UploadHandler,
};

const DEFAULT_ENDPOINT: &str = "/_livecell";

impl LivecellPlugin {
    pub fn new() -> Self {
        Self::with_runtime(LivecellRuntime::default())
    }

    pub fn with_config(config: LivecellLimits) -> Result<Self, String> {
        Ok(Self::with_runtime(LivecellRuntime::try_new(config)?))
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
}

impl Default for LivecellPlugin {
    fn default() -> Self {
        Self::new()
    }
}
