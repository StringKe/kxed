pub(crate) use super::deferred::DeclaredPlugin;
use super::listeners::Listeners;
use super::provide::{ConfiguredState, ProvidedType};
use super::roster::ResidentRoster;
use crate::plugin::{Plugin, PluginManager, PluginRegistry, PluginResult};
use crate::protocol::http::MetricsRenderer;
use crate::protocol::{Router, TcpService, UdpService, Ws};
use crate::server::{HttpListenerConfig, ListenerBinds};
use crate::AppErr;
use kxed_core::ConfigLoader;
use std::collections::BTreeMap;
use std::future::Future;
use std::net::SocketAddr;
use std::panic::Location;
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
    pub(crate) http_listeners: Listeners<kxed_core::HttpListenerService>,
    pub(crate) tcp: Listeners<TcpService>,
    pub(crate) udp: Listeners<UdpService>,
    pub(crate) http_addr: Option<SocketAddr>,
    pub(crate) http_listener_binds: BTreeMap<String, HttpListenerConfig>,
    pub(crate) ws_addr: Option<SocketAddr>,
    pub(crate) tcp_binds: Option<ListenerBinds>,
    pub(crate) udp_binds: Option<ListenerBinds>,
    pub(crate) management_addr: Option<SocketAddr>,
    pub(crate) config_loader: Option<ConfigLoader>,
    pub(crate) task_concurrency: Option<usize>,
    pub(crate) task_store: Option<Arc<dyn kxed_runtime::task::storage::TaskStore>>,
    pub(crate) task_middleware: Vec<Arc<dyn kxed_runtime::task::TaskMiddleware>>,
    pub(crate) fabric_discoveries: Vec<Arc<dyn kxed_runtime::fabric::PeerDiscovery>>,
    pub(crate) fabric_membership: Option<(
        Arc<dyn kxed_runtime::fabric::MembershipBackend>,
        Option<kxed_runtime::fabric::MembershipTermination>,
    )>,
    pub(crate) udp_idle_timeout: Option<Duration>,
    pub(crate) metrics: Option<MetricsRenderer>,
    pub(crate) plugins: PluginRegistry,
    pub(crate) declared_plugins: Vec<DeclaredPlugin>,
    pub(crate) deferred: Vec<super::deferred::DeferredPlugins>,
    pub(crate) version: Option<String>,
    pub(crate) revision: Option<String>,
    pub(crate) api_version: Option<u32>,
    pub(crate) provided: Vec<StateProvider>,
    pub(crate) provided_types: Vec<ProvidedType>,
    pub(crate) configured: Vec<ConfiguredState>,
    pub(crate) webhook_sources: Vec<&'static str>,
    pub(crate) health_checks: Vec<super::health_check::HealthCheck>,
    pub(crate) crons: kxed_runtime::task::CronDeclarations,
    pub(crate) resident_rosters: Vec<ResidentRoster>,
    pub(crate) startup_errors: Vec<String>,
    pub(crate) logging: super::log_setup::LogSetup,
    pub(crate) reporting: kxed_core::report::ErrorReporting,
    /// 命令行 `serve -v` 的次数，入口安装日志时据此提高级别。
    pub(crate) log_verbosity: u8,
    /// 启动档运维命令进程（经 `boot_command` 改写，不对外服务也不领取/投递 Task）。
    pub(crate) is_command_process: bool,
}

pub(crate) type StateProvider = Box<dyn FnOnce(&mut PluginManager) -> PluginResult + Send>;

impl App {
    /// 创建自动组装 framework 默认能力的 backend composition root。
    pub fn new() -> Self {
        Self {
            router: Router::new(),
            http_listeners: Listeners::default(),
            tcp: Listeners::default(),
            udp: Listeners::default(),
            http_addr: None,
            http_listener_binds: BTreeMap::new(),
            ws_addr: None,
            tcp_binds: None,
            udp_binds: None,
            management_addr: None,
            config_loader: None,
            task_concurrency: None,
            task_store: None,
            task_middleware: Vec::new(),
            fabric_discoveries: Vec::new(),
            fabric_membership: None,
            udp_idle_timeout: None,
            metrics: None,
            plugins: PluginRegistry::new(),
            declared_plugins: Vec::new(),
            deferred: Vec::new(),
            version: None,
            revision: None,
            api_version: None,
            provided: Vec::new(),
            provided_types: Vec::new(),
            configured: Vec::new(),
            webhook_sources: Vec::new(),
            health_checks: Vec::new(),
            crons: kxed_runtime::task::CronDeclarations::default(),
            resident_rosters: Vec::new(),
            startup_errors: Vec::new(),
            logging: super::log_setup::LogSetup::FromEnv,
            reporting: kxed_core::report::ErrorReporting::default(),
            log_verbosity: 0,
            is_command_process: false,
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

    /// 业务应用 VCS 修订号，写进 `kxed_build_info{revision}`、`about` 与就绪日志；
    /// 未显式传入时回退使用编译期冻结的 `KXED_BUILD_REVISION`。超过 64 字节或重复调用时 `start` 失败。
    pub fn revision(mut self, revision: impl Into<String>) -> Self {
        set_once(
            &mut self.revision,
            revision.into(),
            "revision",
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

    /// 具名独立 HTTP 监听（不挂主路由，也不暴露探针与运维端点），地址优先取 `HttpListenerService::with_bind_addr`，
    /// 否则取 `server.http.listeners.<name>.bind`；同名注册两次时 `start` 在绑定端口之前失败。
    #[track_caller]
    pub fn http_listener(
        mut self,
        name: impl Into<String>,
        service: kxed_core::HttpListenerService,
    ) -> Self {
        self.http_listeners
            .push(name.into(), service, Location::caller());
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

    /// 覆盖 `server.websocket.bind`，将 WebSocket 路由挂载到独立监听地址；重复调用时 `start` 失败。
    pub fn ws_bind(mut self, addr: SocketAddr) -> Self {
        set_once(&mut self.ws_addr, addr, "ws_bind", &mut self.startup_errors);
        self
    }

    /// 覆盖 `server.management.bind`，将健康探针、指标与诊断端点分离到独立运维监听地址；重复调用时 `start` 失败。
    pub fn management_bind(mut self, addr: SocketAddr) -> Self {
        set_once(
            &mut self.management_addr,
            addr,
            "management_bind",
            &mut self.startup_errors,
        );
        self
    }

    /// 覆盖 `tasks.concurrency` 的本机并发执行槽位数；重复调用时 `start` 失败。
    pub fn task_concurrency(mut self, concurrency: usize) -> Self {
        set_once(
            &mut self.task_concurrency,
            concurrency,
            "task_concurrency",
            &mut self.startup_errors,
        );
        self
    }

    /// 显式注入自定义 [`TaskStore`](kxed_runtime::task::storage::TaskStore)，替代 `tasks.storage.url` 构造的默认后端；重复调用时 `start` 失败。
    pub fn task_store(mut self, store: Arc<dyn kxed_runtime::task::storage::TaskStore>) -> Self {
        set_once(
            &mut self.task_store,
            store,
            "task_store",
            &mut self.startup_errors,
        );
        self
    }

    /// 覆盖 `server.udp.idle_timeout` 的已绑定 UDP 地址空闲回收时长；重复调用时 `start` 失败。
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

    /// 注册全局统一对外 API 错误格式化器（写入 `AppState`，自动供 `JsonRpcPlugin` 与 `McpPlugin` 共用；
    /// HTTP 路由组按前缀作用域在 `Router::group("/api", |r| r.error_formatter(..))` 挂载）。
    pub fn error_formatter(self, formatter: impl kxed_core::ErrorFormatter) -> Self {
        self.provide(kxed_core::SharedErrorFormatter::new(formatter))
    }

    /// 向默认 assembly 追加一个业务、官方或第三方 Plugin。
    pub fn plugin<P: Plugin>(mut self, plugin: P) -> Self {
        self.plugins.register(plugin);
        self
    }

    /// 将一组组合插件展开为标准顶层 Plugin 注册到默认 assembly。
    pub fn bundle<B: crate::plugin::PluginBundle>(mut self, bundle: B) -> Self {
        self.plugins.register_bundle(bundle);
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
