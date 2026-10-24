use super::listeners::Listeners;
use super::provide::{ConfiguredState, ProvidedType};
use crate::plugin::{
    Plugin, PluginId, PluginManager, PluginRegistry, PluginResult, ProcessLocalProbe,
};
use crate::protocol::http::MetricsRenderer;
use crate::protocol::{Router, TcpService, UdpService, Ws};
use crate::runtime::ListenerBinds;
use crate::AppErr;
use kxed_core::ConfigLoader;
use kxed_task::TaskService;
use std::future::Future;
use std::net::SocketAddr;
use std::panic::Location;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

/// backend 组合根：`new` 自动装配 Presence、Event、Task、Resident 与 Transport，应用只追加路由、handler 与 Plugin。
/// ```no_run
/// use kxed::prelude::*;
///
/// async fn index() -> &'static str {
///     "ok\n"
/// }
///
/// #[kxed::main]
/// async fn main() -> kxed::Result<()> {
///     App::new()
///         .version(env!("CARGO_PKG_VERSION"))
///         .routes(|router| {
///             router.route("/", get(index));
///         })
///         .run()
///         .await
/// }
/// ```
pub struct App {
    pub(crate) router: Router,
    pub(crate) tcp: Listeners<TcpService>,
    pub(crate) udp: Listeners<UdpService>,
    pub(crate) http_addr: Option<SocketAddr>,
    pub(crate) ws_addr: Option<SocketAddr>,
    pub(crate) tcp_binds: Option<ListenerBinds>,
    pub(crate) udp_binds: Option<ListenerBinds>,
    pub(crate) management_addr: Option<SocketAddr>,
    pub(crate) config_loader: Option<ConfigLoader>,
    pub(crate) task_concurrency: Option<usize>,
    pub(crate) task_store: Option<Arc<dyn kxed_task::storage::TaskStore>>,
    pub(crate) task_middleware: Vec<Arc<dyn kxed_task::TaskMiddleware>>,
    pub(crate) udp_idle_timeout: Option<Duration>,
    pub(crate) metrics: Option<MetricsRenderer>,
    pub(crate) plugins: PluginRegistry,
    pub(crate) declared_plugins: Vec<DeclaredPlugin>,
    pub(crate) deferred: Vec<super::deferred::DeferredPlugins>,
    pub(crate) version: Option<String>,
    pub(crate) provided: Vec<StateProvider>,
    pub(crate) provided_types: Vec<ProvidedType>,
    pub(crate) configured: Vec<ConfiguredState>,
    pub(crate) webhook_sources: Vec<&'static str>,
    pub(crate) policies: kxed_core::access::PolicyRegistry,
    pub(crate) health_checks: Vec<super::health_check::HealthCheck>,
    pub(crate) crons: Vec<CronRegistration>,
    pub(crate) cron_names: Vec<(&'static str, &'static str)>,
    pub(crate) startup_errors: Vec<String>,
    pub(crate) logging: super::log_setup::LogSetup,
    pub(crate) reporting: kxed_core::report::ErrorReporting,
    /// 命令行 `serve -v` 的次数，入口安装日志时据此提高级别。
    pub(crate) log_verbosity: u8,
}

/// `declare_plugin` 或 `plugins_with` 的一条声明：没有实例时预检按类型执行 [`Plugin::check_type_config`]。
#[derive(Clone, Copy)]
pub(crate) struct DeclaredPlugin {
    pub(crate) id: PluginId,
    pub(crate) check: fn(&ProcessLocalProbe) -> PluginResult,
    pub(crate) embedded: fn() -> Vec<PluginId>,
}

impl DeclaredPlugin {
    /// 这条声明让哪些 plugin 的 section 有读者：它自己与它的 [`Plugin::embedded_plugins`]。
    pub(crate) fn config_reader_ids(&self) -> impl Iterator<Item = PluginId> {
        std::iter::once(self.id).chain((self.embedded)())
    }
}

pub(crate) type StateProvider = Box<dyn FnOnce(&mut PluginManager) -> PluginResult + Send>;
pub(crate) type CronRegistration = Box<
    dyn FnOnce(Arc<TaskService>, u64) -> Pin<Box<dyn Future<Output = crate::Result<()>> + Send>>
        + Send,
>;

impl App {
    /// 创建自动组装 framework 默认能力的 backend composition root。
    pub fn new() -> Self {
        Self {
            router: Router::new(),
            tcp: Listeners::default(),
            udp: Listeners::default(),
            http_addr: None,
            ws_addr: None,
            tcp_binds: None,
            udp_binds: None,
            management_addr: None,
            config_loader: None,
            task_concurrency: None,
            task_store: None,
            task_middleware: Vec::new(),
            udp_idle_timeout: None,
            metrics: None,
            plugins: PluginRegistry::new(),
            declared_plugins: Vec::new(),
            deferred: Vec::new(),
            version: None,
            provided: Vec::new(),
            provided_types: Vec::new(),
            configured: Vec::new(),
            webhook_sources: Vec::new(),
            policies: kxed_core::access::PolicyRegistry::new(),
            health_checks: Vec::new(),
            crons: Vec::new(),
            cron_names: Vec::new(),
            startup_errors: Vec::new(),
            logging: super::log_setup::LogSetup::FromEnv,
            reporting: kxed_core::report::ErrorReporting::default(),
            log_verbosity: 0,
        }
    }

    /// 应用版本，写进 `kxed_build_info{app_version}` 与就绪日志，通常传 `env!("CARGO_PKG_VERSION")`。
    /// 超过 64 字节或重复调用时 `start` 失败。
    pub fn version(mut self, version: impl Into<String>) -> Self {
        set_once(
            &mut self.version,
            version.into(),
            "version",
            &mut self.startup_errors,
        );
        self
    }

    /// 闭包里 `get(a).get(b)` 这类 MethodRouter 自身的重复也由 axum panic，同样收成启动错误。
    pub fn routes(mut self, configure: impl FnOnce(&mut Router)) -> Self {
        let router = &mut self.router;
        if let Err(reason) = kxed_core::catch_route_conflict(|| configure(router)) {
            self.startup_errors
                .push(format!("App::routes panicked: {reason}"));
        }
        self
    }

    /// 现成的 `kxed::axum::Router` 在 `routes` 命令里是一行 `*` 挂载；`kxed::grpc::GrpcRoutes` 按 service 逐行列出。
    /// 传入 Router 自带的 fallback 被丢弃，应用兜底用 `Router::fallback`；要保留它时在 `routes` 里用 `Router::merge_axum`。
    pub fn axum_router(mut self, router: impl crate::protocol::AxumMount) -> Self {
        router.mount(&mut self.router);
        self
    }

    /// handler 与其他协议 handler 共用 Tokio worker，每次 poll 必须有界，不得阻塞。
    /// 框架读泵只预读一条数据帧，handler 不 `recv` 时其后的 Ping 不会得到应答。
    pub fn ws<H, Fut>(mut self, path: &str, handler: H) -> Self
    where
        H: Fn(Ws) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), AppErr>> + Send + 'static,
    {
        self.router.ws(path, handler);
        self
    }

    /// 与 `ws` 相同，并按 `protocols` 协商 `Sec-WebSocket-Protocol`，协商结果由 `Ws::protocol` 给出。
    pub fn ws_with_protocols<H, Fut>(
        mut self,
        path: &str,
        protocols: &[&'static str],
        handler: H,
    ) -> Self
    where
        H: Fn(Ws) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), AppErr>> + Send + 'static,
    {
        self.router.ws_with_protocols(path, protocols, handler);
        self
    }

    /// 具名业务 TCP 监听，地址取 `server.tcp.listeners.<name>.bind`，未配置时取 `server.tcp.bind`。
    /// handler 与其他协议 handler 共用 Tokio worker，每次 poll 必须有界，不得阻塞。
    /// 同名注册两次时 `start` 在绑定端口之前失败，错误给出两处调用位置。
    #[track_caller]
    pub fn tcp(mut self, name: impl Into<String>, service: TcpService) -> Self {
        self.tcp.push(name.into(), service, Location::caller());
        self
    }

    /// 具名业务 UDP 监听，地址取 `server.udp.listeners.<name>.bind`，未配置时取 `server.udp.bind`。
    /// 同名注册两次时 `start` 在绑定端口之前失败，错误给出两处调用位置。
    #[track_caller]
    pub fn udp(mut self, name: impl Into<String>, service: UdpService) -> Self {
        self.udp.push(name.into(), service, Location::caller());
        self
    }

    /// 覆盖 `server.http.bind`；以下单值 setter 重复调用时 `start` 失败。
    pub fn http_bind(mut self, addr: SocketAddr) -> Self {
        set_once(
            &mut self.http_addr,
            addr,
            "http_bind",
            &mut self.startup_errors,
        );
        self
    }

    pub fn ws_bind(mut self, addr: SocketAddr) -> Self {
        set_once(&mut self.ws_addr, addr, "ws_bind", &mut self.startup_errors);
        self
    }

    pub fn management_bind(mut self, addr: SocketAddr) -> Self {
        let slot = &mut self.management_addr;
        set_once(slot, addr, "management_bind", &mut self.startup_errors);
        self
    }

    pub fn task_concurrency(mut self, concurrency: usize) -> Self {
        let slot = &mut self.task_concurrency;
        set_once(
            slot,
            concurrency,
            "task_concurrency",
            &mut self.startup_errors,
        );
        self
    }

    pub fn task_store(mut self, store: Arc<dyn kxed_task::storage::TaskStore>) -> Self {
        set_once(
            &mut self.task_store,
            store,
            "task_store",
            &mut self.startup_errors,
        );
        self
    }

    pub fn udp_idle_timeout(mut self, timeout: Duration) -> Self {
        let slot = &mut self.udp_idle_timeout;
        set_once(slot, timeout, "udp_idle_timeout", &mut self.startup_errors);
        self
    }

    /// 固定文本，每次抓取原样追加到核心 `/metrics` 之后。与 `metrics_renderer` 共用一个槽位，只能调用其中一个一次。
    pub fn metrics_text(mut self, text: impl Into<String>) -> Self {
        let text = Arc::<str>::from(text.into());
        let render: MetricsRenderer = Arc::new(move || text.to_string());
        set_once(
            &mut self.metrics,
            render,
            METRICS_SLOT,
            &mut self.startup_errors,
        );
        self
    }

    /// 每次抓取 `/metrics` 时在 async worker 上同步调用，超时抢占不了它。
    /// 必须廉价：只读内存计数，不得阻塞 I/O、查库或长时间持锁。
    pub fn metrics_renderer<F>(mut self, render: F) -> Self
    where
        F: Fn() -> String + Send + Sync + 'static,
    {
        let render: MetricsRenderer = Arc::new(render);
        set_once(
            &mut self.metrics,
            render,
            METRICS_SLOT,
            &mut self.startup_errors,
        );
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

    /// 声明这个 App 会注册 `P`：预检按它认领 `P` 读取的 section 并执行 [`Plugin::check_type_config`]。
    /// `start` 要求每个声明都有对应的实例，否则在任何 plugin 启动前失败；要连库才能构造的 plugin 优先用 [`App::plugins_with`]。
    pub fn declare_plugin<P: Plugin>(mut self) -> Self {
        self.declare(DeclaredPlugin {
            id: PluginId::of::<P>(),
            check: P::check_type_config,
            embedded: P::embedded_plugins,
        });
        self
    }

    pub(super) fn declare(&mut self, plugin: DeclaredPlugin) {
        if !self
            .declared_plugins
            .iter()
            .any(|declared| declared.id == plugin.id)
        {
            self.declared_plugins.push(plugin);
        }
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

const METRICS_SLOT: &str = "metrics_text/metrics_renderer";

/// 单值 setter 静默覆盖会让先注册的 handler 或地址无声失效，第二次调用记为启动错误，由 `start` 报告。
pub(super) fn set_once<T>(
    slot: &mut Option<T>,
    value: T,
    method: &'static str,
    errors: &mut Vec<String>,
) {
    if slot.is_some() {
        errors.push(format!(
            "App::{method} was called more than once; each App takes a single {method}"
        ));
        return;
    }
    *slot = Some(value);
}
