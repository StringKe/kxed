use super::listeners::Listeners;
use crate::plugin::{
    Plugin, PluginId, PluginManager, PluginRegistry, PluginResult, ProcessLocalProbe,
};
use crate::protocol::http::MetricsRenderer;
use crate::runtime::ListenerBinds;
use crate::{
    AppErr, AxumRouter, CronSchedule, Router, RuntimeConfig, TaskOptions, TaskService, TaskSpec,
    TcpService, UdpService, Ws,
};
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
/// #[kxed::tokio::main]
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
    pub(crate) runtime_config: Option<RuntimeConfig>,
    pub(crate) task_concurrency: Option<usize>,
    pub(crate) task_store: Option<Arc<dyn kxed_task::storage::TaskStore>>,
    pub(crate) udp_idle_timeout: Option<Duration>,
    pub(crate) metrics: Option<MetricsRenderer>,
    pub(crate) plugins: PluginRegistry,
    pub(crate) declared_plugins: Vec<DeclaredPlugin>,
    pub(crate) deferred: Vec<super::deferred::DeferredPlugins>,
    pub(crate) version: Option<String>,
    pub(crate) provided: Vec<StateProvider>,
    pub(crate) crons: Vec<CronRegistration>,
    pub(crate) startup_errors: Vec<String>,
    pub(crate) logging: super::log_setup::LogSetup,
}

/// `declare_plugin` 或 `plugins_with` 的一条声明：没有实例时预检按类型执行 [`Plugin::check_type_config`]。
#[derive(Clone, Copy)]
pub(crate) struct DeclaredPlugin {
    pub(crate) id: PluginId,
    pub(crate) check: fn(&ProcessLocalProbe) -> PluginResult,
}

pub(crate) type StateProvider = Box<dyn FnOnce(&mut PluginManager) -> PluginResult + Send>;
pub(crate) type CronRegistration = Box<
    dyn FnOnce(Arc<TaskService>) -> Pin<Box<dyn Future<Output = crate::Result<()>> + Send>> + Send,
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
            runtime_config: None,
            task_concurrency: None,
            task_store: None,
            udp_idle_timeout: None,
            metrics: None,
            plugins: PluginRegistry::new(),
            declared_plugins: Vec::new(),
            deferred: Vec::new(),
            version: None,
            provided: Vec::new(),
            crons: Vec::new(),
            startup_errors: Vec::new(),
            logging: super::log_setup::LogSetup::FromEnv,
        }
    }

    /// 全部 plugin ready 之后、`start` 返回之前排一个 Cron 计划；排程失败时启动回滚并返回错误。
    /// 计划 id 由内容派生，每次启动重复排同一计划不会多触发；改表达式、payload 或 options 是另一个计划，旧计划要经
    /// `Running::app()` 或 handler 里的 `ctx.schedule_cron` 以旧参数取回 `CronHandle` 再 `cancel()`。
    pub fn cron<T: TaskSpec>(
        mut self,
        task: T,
        schedule: CronSchedule,
        options: TaskOptions,
    ) -> Self {
        self.crons.push(Box::new(move |service: Arc<TaskService>| {
            Box::pin(async move {
                service
                    .schedule_cron(task, schedule, options)
                    .await
                    .map(drop)
                    .map_err(|error| {
                        format!("Cron schedule for {} failed: {error}", T::IDENTITY).into()
                    })
            })
        }));
        self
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

    /// 注入业务 state：handler 与 plugin 按类型用 `state::<T>()` 读到同一个实例，不必为此写 Plugin。
    /// 同一类型只能提供一次，与 plugin 提供的类型重复时 `start` 失败。
    pub fn provide<T>(mut self, value: T) -> Self
    where
        T: Send + Sync + 'static,
    {
        self.provided
            .push(Box::new(move |plugins: &mut PluginManager| {
                plugins.provide(value).map(drop)
            }));
        self
    }

    pub fn routes(mut self, configure: impl FnOnce(&mut Router)) -> Self {
        configure(&mut self.router);
        self
    }

    pub fn axum_router(mut self, router: AxumRouter) -> Self {
        self.router.merge_axum(router);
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

    pub fn runtime_config(mut self, config: RuntimeConfig) -> Self {
        let slot = &mut self.runtime_config;
        set_once(slot, config, "runtime_config", &mut self.startup_errors);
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
fn set_once<T>(slot: &mut Option<T>, value: T, method: &'static str, errors: &mut Vec<String>) {
    if slot.is_some() {
        errors.push(format!(
            "App::{method} was called more than once; each App takes a single {method}"
        ));
        return;
    }
    *slot = Some(value);
}
