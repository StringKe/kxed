use super::relay::ClusterRelay;
use super::{routes::RouteRegistry, upload, LivecellRuntime, MountError, RuntimeInner};
use crate::address::{AddressError, LocalAddressing, PageAddressing};
use crate::{ComponentBox, LiveComponent, NotificationRenderer};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

impl RuntimeInner {
    pub(super) fn max_store_bytes(&self) -> usize {
        self.max_store_bytes.load(Ordering::Relaxed)
    }

    pub(super) fn max_pending_uploads(&self) -> usize {
        self.max_pending_uploads.load(Ordering::Relaxed)
    }

    /// page 与 session token 统一经注入的归址铸造；默认 LocalAddressing 产出与 opaque_token() 相同的 32 hex，宿主注入后决定是否内嵌 Pinned tag。
    pub(super) fn mint_token(&self) -> Result<String, AddressError> {
        self.addressing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .mint()
    }

    pub(super) fn mint_page_token(&self) -> Result<String, MountError> {
        self.mint_token().map_err(|error| match error {
            AddressError::Entropy => MountError::Entropy,
            AddressError::Unavailable => MountError::Addressing,
        })
    }
}

impl LivecellRuntime {
    pub fn with_limits(config: super::LivecellLimits) -> Result<Self, String> {
        config.validate()?;
        Ok(Self::from_validated_config(config))
    }

    pub(super) fn from_validated_config(config: super::LivecellLimits) -> Self {
        let host_limits = super::page_render::HostLimits::default();
        Self {
            inner: Arc::new(RuntimeInner {
                max_store_bytes: AtomicUsize::new(host_limits.max_store_bytes),
                max_pending_uploads: AtomicUsize::new(host_limits.max_pending_uploads),
                config,
                accepting: AtomicBool::new(true),
                recovery: AtomicBool::new(false),
                recovery_keys: Default::default(),
                viewer_scope_key: Default::default(),
                addressing: Mutex::new(Arc::new(LocalAddressing)),
                cluster_relay: Mutex::new(None),
                has_navigation_authorizer: AtomicBool::new(false),
                navigation_authorizer: Mutex::new(None),
                routes: Mutex::new(RouteRegistry::default()),
                pages: RwLock::new(HashMap::new()),
                mounting: Default::default(),
                retiring: Mutex::new(Vec::new()),
                deferred_retirements: Mutex::new(tokio::task::JoinSet::new()),
                counters: Default::default(),
                topics: Mutex::new(Default::default()),
                sessions: RwLock::new(Default::default()),
                pending_uploads: Mutex::new(upload::PendingUploads::default()),
                notification_renderer: Mutex::new(NotificationRenderer::default()),
                upload_handler: Mutex::new(None),
                #[cfg(feature = "sdui")]
                rich_text: Default::default(),
                upload_store_degraded: AtomicBool::new(false),
                i18n: Default::default(),
                locale_cookie: Default::default(),
                procedures: Default::default(),
                procedure_uses: Mutex::new(Vec::new()),
                assets: Mutex::new(crate::Assets::default()),
                has_retired: AtomicBool::new(false),
                retired: Mutex::new(Default::default()),
                remounts: Mutex::new(Default::default()),
                mount_capacity_reject_total: Default::default(),
                capacity_warnings: Default::default(),
            }),
        }
    }

    pub fn page<C, F>(&self, path: impl Into<String>, factory: F) -> Result<(), MountError>
    where
        C: LiveComponent,
        F: Fn() -> C + Send + Sync + 'static,
    {
        self.insert_page(path.into(), factory, false)
    }

    /// 声明可缓存的匿名首屏：GET 只渲染匿名视图，不挂 page、不发 session cookie，响应可被浏览器与 CDN 缓存；
    /// 页面上要交互的部分由浏览器在第一条命令之前自行挂载，见 `mount_cacheable`。
    pub fn cacheable_page<C, F>(
        &self,
        path: impl Into<String>,
        factory: F,
    ) -> Result<(), MountError>
    where
        C: LiveComponent,
        F: Fn() -> C + Send + Sync + 'static,
    {
        self.insert_page(path.into(), factory, true)
    }

    fn insert_page<C, F>(&self, path: String, factory: F, cacheable: bool) -> Result<(), MountError>
    where
        C: LiveComponent,
        F: Fn() -> C + Send + Sync + 'static,
    {
        for (name, usage) in super::probe_page_uses(&path, &factory)? {
            self.declare_procedure(format!("page {path}"), name, usage)?;
        }
        let mut routes = self.inner.routes.lock().unwrap_or_else(|e| e.into_inner());
        routes.insert(
            path,
            Arc::new(move || ComponentBox::new(factory())),
            cacheable,
        )
    }

    /// 路由表里登记为可缓存的 pattern，宿主据此给它挂缓存首屏的 GET handler。
    pub fn is_cacheable_page(&self, pattern: &str) -> bool {
        self.inner
            .routes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_cacheable(pattern)
    }

    pub fn paths(&self) -> Vec<String> {
        self.inner
            .routes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .paths()
    }

    pub fn sweep_interval(&self) -> std::time::Duration {
        self.inner.config.sweep_interval
    }

    /// 打开或关闭恢复能力（store 快照、restore 标记与 Remount）。宿主在启动期依据 `livecell.recovery` 配置、集群配置与进程角色判定后调用一次。
    pub fn set_recovery_enabled(&self, enabled: bool) {
        self.inner.recovery.store(enabled, Ordering::Release);
    }

    pub fn is_recovery_enabled(&self) -> bool {
        self.inner.is_recovery_enabled()
    }

    /// store 快照预算与挂起上传票据上限的唯一入口，未调用时为 256 KiB 与 256。宿主从 `livecell.recovery.max_store_bytes` 与 `livecell.forward.max_pending_uploads` 注入。
    pub fn set_host_limits(
        &self,
        max_store_bytes: usize,
        max_pending_uploads: usize,
    ) -> Result<(), String> {
        if max_store_bytes == 0 || max_pending_uploads == 0 {
            return Err(
                "Livecell max_store_bytes and max_pending_uploads must be greater than zero"
                    .to_string(),
            );
        }
        self.inner
            .max_store_bytes
            .store(max_store_bytes, Ordering::Relaxed);
        self.inner
            .max_pending_uploads
            .store(max_pending_uploads, Ordering::Relaxed);
        Ok(())
    }

    /// 注入宿主归址策略：page 与 session token 的字节从此由宿主决定（集群模式下内嵌 Pinned tag）。未注入时使用 LocalAddressing，token 不内嵌节点 tag。
    pub fn set_addressing(&self, addressing: Arc<dyn PageAddressing>) {
        *self
            .inner
            .addressing
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = addressing;
    }

    /// 注入集群扇出回调：服务端主动投递完成后经它把 effect 连同 assets 交给宿主跨节点转发。未注入时引擎不做任何跨节点动作。
    pub fn set_cluster_relay(&self, relay: ClusterRelay) {
        *self
            .inner
            .cluster_relay
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(relay);
    }

    /// 注入目标路径裁决：navigate 与 remount 的目标路径不经 HTTP router，宿主用它按同一套规则复核。未注入时两条路径不复核目标。
    pub fn set_navigation_authorizer(&self, authorizer: impl super::NavigationAuthorizer) {
        *self
            .inner
            .navigation_authorizer
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(authorizer));
        self.inner
            .has_navigation_authorizer
            .store(true, Ordering::Release);
    }

    /// 宿主把 store 快照上限一并发给浏览器，重挂的表单态截断才按真实配置而不是硬编码常量。
    pub fn max_store_bytes(&self) -> usize {
        self.inner.max_store_bytes()
    }

    pub fn set_notification_renderer(&self, renderer: NotificationRenderer) {
        *self
            .inner
            .notification_renderer
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = renderer;
    }

    /// 宿主在启动时装入一次，之后 mount、event 与 query 的 ctx 都经它调用 procedure；再次装入返回 `false` 并保持原值。
    pub fn set_procedure_runner(&self, runner: Arc<dyn crate::ProcedureRunner>) -> bool {
        self.inner.procedures.set(runner).is_ok()
    }

    /// 宿主装入的 runner；宿主经 `as_any` 取回自己的实现，在回调之外拿到同一份应用状态。
    pub fn procedure_runner(&self) -> Option<Arc<dyn crate::ProcedureRunner>> {
        self.inner.procedures.get().cloned()
    }

    /// 页面回调之外的宿主入口（Fly 的导出与导入路由）按 `viewer` 的身份跑 `future`，期间 `current_procedures()` 与回调里一致，Resource 的 procedure 槽位才取得到本页身份。
    pub async fn within_procedures<F: std::future::Future>(
        &self,
        viewer: &crate::Viewer,
        future: F,
    ) -> F::Output {
        crate::live::within(self.procedure_runner(), viewer, future).await
    }

    /// 宿主挂载 Livecell 的路径：写进页面数据里的静态文件地址不经过响应的资产改写。
    #[doc(hidden)]
    pub fn set_asset_endpoint(&self, endpoint: &str) {
        #[cfg(feature = "sdui")]
        self.update_rich_text(|settings| settings.endpoint = Some(endpoint.to_string()));
        #[cfg(not(feature = "sdui"))]
        let _ = endpoint;
    }

    #[cfg(feature = "sdui")]
    pub(crate) fn rich_text_settings(&self) -> Arc<crate::sdui::rich_text::Settings> {
        self.inner
            .rich_text
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    #[cfg(feature = "sdui")]
    pub(crate) fn update_rich_text(
        &self,
        change: impl FnOnce(&mut crate::sdui::rich_text::Settings),
    ) {
        let mut settings = self
            .inner
            .rich_text
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        change(Arc::make_mut(&mut settings));
    }

    pub fn set_upload_handler(&self, handler: crate::UploadHandler) {
        *self
            .inner
            .upload_handler
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(handler);
    }

    /// 未注册 UploadHandler 时为 `None`。
    pub fn upload_locality(&self) -> Option<crate::UploadLocality> {
        self.inner
            .upload_handler
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(crate::UploadHandler::declared_locality)
    }

    /// 宿主判定进程已进入集群而 handler 没有声明共享存储时调用，经指标快照导出为 gauge。
    pub fn report_upload_store_degraded(&self) {
        self.inner
            .upload_store_degraded
            .store(true, Ordering::Release);
    }

    /// 本机渲染登记过的资产优先，其次是编译期资产表：后者让集群里任一节点都能服务别的节点渲染出来的 file 资产 URL。
    pub fn asset(&self, logical_path: &str) -> Option<&'static str> {
        self.inner
            .assets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .file(logical_path)
            .or_else(|| crate::asset::resolve_compiled(logical_path))
    }

    /// 与 `asset` 同一查找顺序，但返回本机持有的 `'static` 源：Relay 重建资产时逻辑路径与内容都取本机已有的值，对端送来的字符串只用于比对，不进入进程常驻内存。
    pub fn registered_file(&self, request_path: &str) -> Option<crate::AssetSource> {
        self.inner
            .assets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .file_source(request_path)
            .or_else(|| crate::asset::resolve_source(request_path))
    }

    /// 本机渲染登记过或 `style!`/`script!` 编译期声明过的 remote URL。
    pub fn registered_remote(&self, url: &str) -> Option<&'static str> {
        self.inner
            .assets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remote(url)
            .or_else(|| crate::asset::resolve_remote(url))
    }
}
