use super::{routes::RouteRegistry, upload, LivewireRuntime, MountError, RuntimeInner};
use crate::{LiveComponent, NotificationRenderer, TopicAuthorizer};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

impl LivewireRuntime {
    pub fn try_new(config: super::LivewireLimits) -> Result<Self, String> {
        config.validate()?;
        Ok(Self::from_validated_config(config))
    }

    pub(super) fn from_validated_config(config: super::LivewireLimits) -> Self {
        Self {
            inner: Arc::new(RuntimeInner {
                config,
                accepting: AtomicBool::new(true),
                recovery: AtomicBool::new(false),
                routes: Mutex::new(RouteRegistry::default()),
                pages: Mutex::new(HashMap::new()),
                sessions: Mutex::new(HashMap::new()),
                pending_uploads: Mutex::new(upload::PendingUploads::default()),
                notification_renderer: Mutex::new(NotificationRenderer::default()),
                topic_authorizer: Mutex::new(TopicAuthorizer::default()),
                upload_handler: Mutex::new(None),
                assets: Mutex::new(crate::Assets::default()),
                retired: Mutex::new(std::collections::VecDeque::new()),
            }),
        }
    }

    pub fn page<C, F>(&self, path: impl Into<String>, factory: F) -> Result<(), MountError>
    where
        C: LiveComponent,
        F: Fn() -> C + Send + Sync + 'static,
    {
        let path = path.into();
        let mut routes = self.inner.routes.lock().expect("Livewire route registry");
        routes.insert(path, Arc::new(move || Box::new(factory())))
    }

    pub fn paths(&self) -> Vec<String> {
        self.inner
            .routes
            .lock()
            .expect("Livewire route registry")
            .paths()
    }

    pub fn sweep_interval(&self) -> std::time::Duration {
        self.inner.config.sweep_interval
    }

    /// 打开或关闭恢复能力（store 快照、restore 标记与 Remount）。宿主在启动期
    /// 依据 `livewire.recovery` 配置与 `is_clustered()` 判定后调用一次。
    pub fn recovery(&self, enabled: bool) {
        self.inner.recovery.store(enabled, Ordering::Release);
    }

    pub fn notification_renderer(&self, renderer: NotificationRenderer) {
        *self
            .inner
            .notification_renderer
            .lock()
            .expect("Livewire notification renderer") = renderer;
    }

    pub fn topic_authorizer(&self, authorizer: TopicAuthorizer) {
        *self
            .inner
            .topic_authorizer
            .lock()
            .expect("Livewire topic authorizer") = authorizer;
    }

    pub fn upload_handler(&self, handler: crate::UploadHandler) {
        *self
            .inner
            .upload_handler
            .lock()
            .expect("Livewire upload handler") = Some(handler);
    }

    pub fn asset(&self, logical_path: &str) -> Option<&'static str> {
        self.inner
            .assets
            .lock()
            .expect("Livewire asset registry")
            .file(logical_path)
    }
}
