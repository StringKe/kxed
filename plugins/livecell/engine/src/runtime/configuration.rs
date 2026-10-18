use super::relay::ClusterRelay;
use super::{routes::RouteRegistry, upload, LivecellRuntime, MountError, RuntimeInner};
use crate::address::{AddressError, LocalAddressing, PageAddressing};
use crate::{ComponentBox, LiveComponent, NotificationRenderer, TopicAuthorizer};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

impl RuntimeInner {
    pub(super) fn max_store_bytes(&self) -> usize {
        self.host_limits
            .lock()
            .expect("Livecell host limits")
            .max_store_bytes
    }

    pub(super) fn max_pending_uploads(&self) -> usize {
        self.host_limits
            .lock()
            .expect("Livecell host limits")
            .max_pending_uploads
    }

    /// page 与 session token 统一经注入的归址铸造；默认 LocalAddressing 产出与
    /// opaque_token() 相同的 32 hex，宿主注入后决定是否内嵌 Pinned tag。
    pub(super) fn mint_token(&self) -> Result<String, AddressError> {
        self.addressing.lock().expect("Livecell addressing").mint()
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
        Self {
            inner: Arc::new(RuntimeInner {
                host_limits: Mutex::new(super::page_render::HostLimits::default()),
                config,
                accepting: AtomicBool::new(true),
                recovery: AtomicBool::new(false),
                addressing: Mutex::new(Arc::new(LocalAddressing)),
                cluster_relay: Mutex::new(None),
                navigation_authorizer: Mutex::new(None),
                routes: Mutex::new(RouteRegistry::default()),
                pages: Mutex::new(HashMap::new()),
                mounting: Default::default(),
                retiring: Mutex::new(Vec::new()),
                deferred_retirements: Mutex::new(tokio::task::JoinSet::new()),
                counters: Default::default(),
                topics: Mutex::new(Default::default()),
                sessions: Mutex::new(Default::default()),
                pending_uploads: Mutex::new(upload::PendingUploads::default()),
                notification_renderer: Mutex::new(NotificationRenderer::default()),
                topic_authorizer: Mutex::new(TopicAuthorizer::default()),
                upload_handler: Mutex::new(None),
                upload_store_degraded: AtomicBool::new(false),
                i18n: Default::default(),
                assets: Mutex::new(crate::Assets::default()),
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
        let path = path.into();
        let mut routes = self.inner.routes.lock().expect("Livecell route registry");
        routes.insert(path, Arc::new(move || ComponentBox::new(factory())))
    }

    pub fn paths(&self) -> Vec<String> {
        self.inner
            .routes
            .lock()
            .expect("Livecell route registry")
            .paths()
    }

    pub fn sweep_interval(&self) -> std::time::Duration {
        self.inner.config.sweep_interval
    }

    /// 打开或关闭恢复能力（store 快照、restore 标记与 Remount）。宿主在启动期
    /// 依据 `livecell.recovery` 配置与 `is_clustered()` 判定后调用一次。
    pub fn set_recovery_enabled(&self, enabled: bool) {
        self.inner.recovery.store(enabled, Ordering::Release);
    }

    pub fn is_recovery_enabled(&self) -> bool {
        self.inner.is_recovery_enabled()
    }

    /// store 快照预算与挂起上传票据上限的唯一入口，未调用时为 256 KiB 与 256。宿主从
    /// `livecell.recovery.max_store_bytes` 与 `livecell.forward.max_pending_uploads` 注入。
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
        let mut limits = self.inner.host_limits.lock().expect("Livecell host limits");
        limits.max_store_bytes = max_store_bytes;
        limits.max_pending_uploads = max_pending_uploads;
        Ok(())
    }

    /// 注入宿主归址策略：page 与 session token 的字节从此由宿主决定（集群模式下
    /// 内嵌 Pinned tag）。未注入时使用 LocalAddressing，token 不内嵌节点 tag。
    pub fn set_addressing(&self, addressing: Arc<dyn PageAddressing>) {
        *self.inner.addressing.lock().expect("Livecell addressing") = addressing;
    }

    /// 注入集群扇出回调：服务端主动投递完成后经它把 effect 连同 assets 交给宿主
    /// 跨节点转发。未注入时引擎不做任何跨节点动作。
    pub fn set_cluster_relay(&self, relay: ClusterRelay) {
        *self
            .inner
            .cluster_relay
            .lock()
            .expect("Livecell cluster relay") = Some(relay);
    }

    /// 注入目标路径裁决：navigate 与 remount 的目标路径不经 HTTP router，宿主用它
    /// 按同一套规则复核。未注入时两条路径不复核目标。
    pub fn set_navigation_authorizer(&self, authorizer: impl super::NavigationAuthorizer) {
        *self
            .inner
            .navigation_authorizer
            .lock()
            .expect("Livecell navigation authorizer") = Some(Arc::new(authorizer));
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
            .expect("Livecell notification renderer") = renderer;
    }

    pub fn set_topic_authorizer(&self, authorizer: TopicAuthorizer) {
        *self
            .inner
            .topic_authorizer
            .lock()
            .expect("Livecell topic authorizer") = authorizer;
    }

    pub fn set_upload_handler(&self, handler: crate::UploadHandler) {
        *self
            .inner
            .upload_handler
            .lock()
            .expect("Livecell upload handler") = Some(handler);
    }

    /// 未注册 UploadHandler 时为 `None`。
    pub fn upload_locality(&self) -> Option<crate::UploadLocality> {
        self.inner
            .upload_handler
            .lock()
            .expect("Livecell upload handler")
            .as_ref()
            .map(crate::UploadHandler::declared_locality)
    }

    /// 宿主判定进程已进入集群而 handler 没有声明共享存储时调用，经指标快照导出为 gauge。
    pub fn report_upload_store_degraded(&self) {
        self.inner
            .upload_store_degraded
            .store(true, Ordering::Release);
    }

    /// 本机渲染登记过的资产优先，其次是编译期资产表：后者让集群里任一节点都能服务
    /// 别的节点渲染出来的 file 资产 URL。
    pub fn asset(&self, logical_path: &str) -> Option<&'static str> {
        self.inner
            .assets
            .lock()
            .expect("Livecell asset registry")
            .file(logical_path)
            .or_else(|| crate::asset::resolve_compiled(logical_path))
    }

    /// 与 `asset` 同一查找顺序，但返回本机持有的 `'static` 源：Relay 重建资产时逻辑路径与内容
    /// 都取本机已有的值，对端送来的字符串只用于比对，不进入进程常驻内存。
    pub fn registered_file(&self, request_path: &str) -> Option<crate::AssetSource> {
        self.inner
            .assets
            .lock()
            .expect("Livecell asset registry")
            .file_source(request_path)
            .or_else(|| crate::asset::resolve_source(request_path))
    }

    /// 本机渲染登记过或 `style!`/`script!` 编译期声明过的 remote URL。
    pub fn registered_remote(&self, url: &str) -> Option<&'static str> {
        self.inner
            .assets
            .lock()
            .expect("Livecell asset registry")
            .remote(url)
            .or_else(|| crate::asset::resolve_remote(url))
    }
}
