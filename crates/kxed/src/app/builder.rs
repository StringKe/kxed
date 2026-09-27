use crate::plugin::{Plugin, PluginRegistry};
use crate::protocol::http::MetricsRenderer;
use crate::{
    AppErr, AxumRouter, ConnCtx, Datagram, Events, LengthPrefixTcpFramer, Router, RuntimeConfig,
    Tcp, TcpFn, TcpFramer, UdpCtx, UdpFn, Ws,
};
#[cfg(test)]
use kxed_fabric::FabricConfig as InternalFabricConfig;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

pub struct App {
    pub(crate) router: Router,
    pub(crate) tcp: Option<TcpFn>,
    pub(crate) tcp_framer: Arc<dyn TcpFramer>,
    pub(crate) tcp_default_framer: bool,
    pub(crate) udp: Option<UdpFn>,
    pub(crate) events: Events,
    pub(crate) http_addr: Option<SocketAddr>,
    pub(crate) ws_addr: Option<SocketAddr>,
    pub(crate) tcp_addr: Option<SocketAddr>,
    pub(crate) udp_addr: Option<SocketAddr>,
    pub(crate) management_addr: Option<SocketAddr>,
    pub(crate) runtime_config: Option<RuntimeConfig>,
    pub(crate) task_concurrency: Option<usize>,
    pub(crate) task_store: Option<Arc<dyn kxed_task::storage::TaskStore>>,
    pub(crate) udp_idle_timeout: Option<Duration>,
    pub(crate) metrics: Option<MetricsRenderer>,
    pub(crate) plugins: PluginRegistry,
}

impl App {
    /// 创建自动组装 framework 默认能力的 backend composition root。
    pub fn new() -> Self {
        Self {
            router: Router::new(),
            tcp: None,
            tcp_framer: Arc::new(LengthPrefixTcpFramer),
            tcp_default_framer: true,
            udp: None,
            events: Events::default(),
            http_addr: None,
            ws_addr: None,
            tcp_addr: None,
            udp_addr: None,
            management_addr: None,
            runtime_config: None,
            task_concurrency: None,
            task_store: None,
            udp_idle_timeout: None,
            metrics: None,
            plugins: PluginRegistry::new(),
        }
    }

    pub fn routes(mut self, configure: impl FnOnce(&mut Router)) -> Self {
        configure(&mut self.router);
        self
    }

    pub fn axum_router(mut self, router: AxumRouter) -> Self {
        self.router.merge_axum(router);
        self
    }

    pub fn ws<H, Fut>(mut self, path: &str, handler: H) -> Self
    where
        H: Fn(Ws, ConnCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), AppErr>> + Send + 'static,
    {
        self.router.ws(path, handler);
        self
    }

    pub fn on_tcp<H, Fut>(mut self, handler: H) -> Self
    where
        H: Fn(Tcp, ConnCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), AppErr>> + Send + 'static,
    {
        let handler = Arc::new(handler);
        self.tcp = Some(Arc::new(move |socket, ctx| Box::pin(handler(socket, ctx))));
        self
    }

    pub fn tcp_framer<F>(mut self, framer: F) -> Self
    where
        F: TcpFramer,
    {
        self.tcp_default_framer =
            std::any::TypeId::of::<F>() == std::any::TypeId::of::<LengthPrefixTcpFramer>();
        self.tcp_framer = Arc::new(framer);
        self
    }

    pub fn on_udp<H, Fut>(mut self, handler: H) -> Self
    where
        H: Fn(Datagram, UdpCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), AppErr>> + Send + 'static,
    {
        let handler = Arc::new(handler);
        self.udp = Some(Arc::new(move |datagram, ctx| {
            Box::pin(handler(datagram, ctx))
        }));
        self
    }

    pub fn events(mut self, configure: impl FnOnce(&mut Events)) -> Self {
        configure(&mut self.events);
        self
    }

    pub fn http_bind(mut self, addr: SocketAddr) -> Self {
        self.http_addr = Some(addr);
        self
    }

    pub fn ws_bind(mut self, addr: SocketAddr) -> Self {
        self.ws_addr = Some(addr);
        self
    }

    pub fn tcp_bind(mut self, addr: SocketAddr) -> Self {
        self.tcp_addr = Some(addr);
        self
    }

    pub fn udp_bind(mut self, addr: SocketAddr) -> Self {
        self.udp_addr = Some(addr);
        self
    }

    pub fn management_bind(mut self, addr: SocketAddr) -> Self {
        self.management_addr = Some(addr);
        self
    }

    pub fn runtime_config(mut self, config: RuntimeConfig) -> Self {
        self.runtime_config = Some(config);
        self
    }

    #[cfg(test)]
    pub(crate) fn fabric_config(mut self, config: InternalFabricConfig) -> Self {
        let mut runtime = RuntimeConfig::ephemeral().expect("test runtime config");
        runtime.inner = config;
        self.runtime_config = Some(runtime);
        self
    }

    pub fn task_concurrency(mut self, concurrency: usize) -> Self {
        self.task_concurrency = Some(concurrency);
        self
    }

    pub fn task_store(mut self, store: Arc<dyn kxed_task::storage::TaskStore>) -> Self {
        self.task_store = Some(store);
        self
    }

    pub fn udp_idle_timeout(mut self, timeout: Duration) -> Self {
        self.udp_idle_timeout = Some(timeout);
        self
    }

    pub fn metrics_text(mut self, text: impl Into<String>) -> Self {
        let text = Arc::<str>::from(text.into());
        self.metrics = Some(Arc::new(move || text.to_string()));
        self
    }

    pub fn metrics_renderer<F>(mut self, render: F) -> Self
    where
        F: Fn() -> String + Send + Sync + 'static,
    {
        self.metrics = Some(Arc::new(render));
        self
    }

    /// 向默认 assembly 追加一个业务、官方或第三方 Plugin。
    pub fn plugin<P: Plugin>(mut self, plugin: P) -> Self {
        self.plugins.register(plugin);
        self
    }

    /// 把第三方或业务提供的 Plugin collection 追加到默认 assembly。
    pub fn plugins(mut self, plugins: PluginRegistry) -> Self {
        self.plugins.extend(plugins);
        self
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}
