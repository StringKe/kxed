use super::admission::{ConnectionAdmission, ConnectionAdmissionRejects};
use super::config::TransportLimits;
use super::metrics::http::{
    HttpHandlerTimeouts, HttpRequestAbandons, HttpRequestAdmissionRejects, HttpResponseClasses,
};
pub(crate) use super::metrics::receiver_rejects::ReceiverRejectMetrics;
use super::udp::bindings::UdpBindingRegistry;
use crate::connection::ConnInner;
use crate::outbound::datagram::DatagramSender;
use crate::plugin::{AppState, PluginLifecycle, PluginReadiness};
use crate::protocol::http::MetricsRenderer;
use crate::protocol::{Tcp, Udp};
use crate::topic::TopicFanout;
use crate::AppErr;
use kxed_core::{WsGetFn, WsHandlerFn};
use kxed_runtime::event::EventService;
use kxed_runtime::fabric::{FabricHandle, ProcessCapabilities};
use kxed_runtime::presence::PresenceRuntime;
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, LazyLock, Weak};
use tokio::sync::watch;
use tokio::task::JoinHandle;

pub(crate) const UDP_HANDLER_CAPACITY: usize = 256;
pub(crate) type HandlerFut = Pin<Box<dyn Future<Output = std::result::Result<(), AppErr>> + Send>>;

/// 应用与 plugin 注册的 WebSocket handler 同为 `Fn(Ws)`，挂在同一张路由表上。
pub(crate) struct WsRoute {
    pub(crate) path: String,
    pub(crate) handler: WsHandlerFn,
    pub(crate) get: Option<WsGetFn>,
    /// 按服务端偏好排列的子协议；握手回显客户端请求中第一个出现在这里的项。
    pub(crate) protocols: Vec<&'static str>,
}

impl From<kxed_core::WsRoute> for WsRoute {
    fn from(route: kxed_core::WsRoute) -> Self {
        Self {
            path: route.path,
            handler: route.handler,
            get: route.get,
            protocols: route.protocols,
        }
    }
}

pub(crate) type TcpFn = Arc<dyn Fn(Tcp) -> HandlerFut + Send + Sync>;
pub(crate) type UdpFn = Arc<dyn Fn(Udp) -> HandlerFut + Send + Sync>;

pub(crate) static APP_SLOT: LazyLock<Arc<tokio::sync::Mutex<()>>> =
    LazyLock::new(|| Arc::new(tokio::sync::Mutex::new(())));

pub(crate) enum RuntimeTask {
    Plain(JoinHandle<()>),
    Http(JoinHandle<std::io::Result<()>>),
    UdpWriter(JoinHandle<()>),
    /// 停机时要等已接纳的 datagram handler，与 HTTP 连接共用 Transport 切片。
    UdpReceive(JoinHandle<()>),
}

impl RuntimeTask {
    pub(crate) fn is_finished(&self) -> bool {
        match self {
            Self::Plain(task) | Self::UdpWriter(task) | Self::UdpReceive(task) => {
                task.is_finished()
            }
            Self::Http(task) => task.is_finished(),
        }
    }

    pub(super) fn is_udp_writer(&self) -> bool {
        matches!(self, Self::UdpWriter(_))
    }

    pub(super) fn is_http(&self) -> bool {
        matches!(self, Self::Http(_))
    }

    pub(super) fn is_udp_receive(&self) -> bool {
        matches!(self, Self::UdpReceive(_))
    }

    pub(super) fn abort_handle(&self) -> tokio::task::AbortHandle {
        match self {
            Self::Plain(task) | Self::UdpWriter(task) | Self::UdpReceive(task) => {
                task.abort_handle()
            }
            Self::Http(task) => task.abort_handle(),
        }
    }

    pub(super) fn abort(&self) {
        self.abort_handle().abort();
    }

    pub(super) async fn join(mut self) -> Option<String> {
        match &mut self {
            Self::Plain(task) => match task.await {
                Ok(()) => None,
                Err(error) if error.is_cancelled() => None,
                Err(error) => Some(format!("runtime task: {error}")),
            },
            Self::Http(task) => match task.await {
                Ok(Ok(())) => None,
                Ok(Err(error)) => Some(format!("HTTP server: {error}")),
                Err(error) if error.is_cancelled() => None,
                Err(error) => Some(format!("HTTP task: {error}")),
            },
            Self::UdpWriter(task) => match task.await {
                Ok(()) => None,
                Err(error) if error.is_cancelled() => None,
                Err(error) => Some(format!("UDP writer task: {error}")),
            },
            Self::UdpReceive(task) => match task.await {
                Ok(()) => None,
                Err(error) if error.is_cancelled() => None,
                Err(error) => Some(format!("UDP receive task: {error}")),
            },
        }
    }
}

impl Drop for RuntimeTask {
    fn drop(&mut self) {
        self.abort();
    }
}

pub(crate) struct TrackedChildTask {
    pub(super) task: Option<JoinHandle<ConnectionAdmission>>,
}

impl TrackedChildTask {
    pub(super) fn new(task: JoinHandle<ConnectionAdmission>) -> Self {
        Self { task: Some(task) }
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.task
            .as_ref()
            .is_none_or(tokio::task::JoinHandle::is_finished)
    }

    pub(super) fn abort(&self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }

    pub(super) async fn join(mut self) -> std::result::Result<(), tokio::task::JoinError> {
        let result = self.task.as_mut().expect("child task is present").await;
        self.task.take();
        result.map(drop)
    }
}

impl Drop for TrackedChildTask {
    fn drop(&mut self) {
        self.abort();
    }
}

pub(super) struct ShutdownTaskSet<'a> {
    runtime: &'a Runtime,
    runtime_tasks: Vec<RuntimeTask>,
    udp_receivers: Vec<RuntimeTask>,
    udp_writers: Vec<RuntimeTask>,
    child_tasks: Vec<TrackedChildTask>,
}

impl<'a> ShutdownTaskSet<'a> {
    pub(super) fn collect(runtime: &'a Runtime) -> Self {
        let tasks = std::mem::take(&mut *runtime.tasks.lock());
        let (udp_writers, tasks): (Vec<_>, Vec<_>) =
            tasks.into_iter().partition(RuntimeTask::is_udp_writer);
        let (udp_receivers, runtime_tasks) =
            tasks.into_iter().partition(RuntimeTask::is_udp_receive);
        let child_tasks = runtime.close_child_tasks().into_values().collect();
        Self {
            runtime,
            runtime_tasks,
            udp_receivers,
            udp_writers,
            child_tasks,
        }
    }

    pub(super) fn abort_pending(&self) {
        for task in self.runtime_tasks.iter().chain(&self.udp_receivers) {
            task.abort();
        }
        for task in &self.udp_writers {
            task.abort();
        }
        for task in &self.child_tasks {
            task.abort();
        }
    }

    pub(super) fn take_runtime_tasks(&mut self) -> Vec<RuntimeTask> {
        std::mem::take(&mut self.runtime_tasks)
    }

    pub(super) fn take_udp_receivers(&mut self) -> Vec<RuntimeTask> {
        std::mem::take(&mut self.udp_receivers)
    }

    pub(super) fn take_udp_writers(&mut self) -> Vec<RuntimeTask> {
        std::mem::take(&mut self.udp_writers)
    }

    pub(super) fn take_child_tasks(&mut self) -> Vec<TrackedChildTask> {
        std::mem::take(&mut self.child_tasks)
    }
}

impl Drop for ShutdownTaskSet<'_> {
    fn drop(&mut self) {
        self.abort_pending();
        self.runtime.clear_udp_bindings();
    }
}

pub(crate) struct ChildTaskRegistry {
    pub(crate) open: bool,
    pub(crate) tasks: HashMap<u64, TrackedChildTask>,
    #[cfg(test)]
    pub(crate) reap_scans: usize,
}

impl ChildTaskRegistry {
    pub(super) fn new() -> Self {
        Self {
            open: true,
            tasks: HashMap::new(),
            #[cfg(test)]
            reap_scans: 0,
        }
    }

    pub(super) fn reap_finished(&mut self) -> usize {
        #[cfg(test)]
        {
            self.reap_scans += 1;
        }
        let previous = self.tasks.len();
        self.tasks.retain(|_, task| !task.is_finished());
        previous - self.tasks.len()
    }
}

pub(crate) struct Runtime {
    pub(crate) plugin_state: AppState,
    pub(crate) plugin_readiness: Option<PluginReadiness>,
    pub(crate) plugin_lifecycle: Option<PluginLifecycle>,
    pub(crate) fabric: FabricHandle,
    pub(crate) dispatch_load: Arc<crate::mailbox::DispatchLoad>,
    pub(crate) placement_readiness: Arc<super::placement::PlacementReadiness>,
    pub(crate) capabilities: ProcessCapabilities,
    pub(crate) presence: Arc<PresenceRuntime>,
    pub(crate) ready: Arc<AtomicBool>,
    pub(crate) retiring: Arc<AtomicBool>,
    pub(super) operational: AtomicBool,
    pub(crate) limits: TransportLimits,
    pub(crate) connection_capacity: usize,
    pub(crate) connection_slots: Arc<tokio::sync::Semaphore>,
    pub(super) source_quota: super::source_quota::SourceQuota,
    pub(super) connection_admission_rejects: ConnectionAdmissionRejects,
    pub(super) http_request_slots: Arc<tokio::sync::Semaphore>,
    pub(super) http_request_admission_rejects: HttpRequestAdmissionRejects,
    pub(super) http_responses: HttpResponseClasses,
    pub(super) http_request_abandons: HttpRequestAbandons,
    pub(crate) shutdown_metrics: super::metrics::shutdown::ShutdownMetrics,
    pub(super) version_skew: super::version_skew::VersionSkew,
    pub(crate) http_handler_timeouts: HttpHandlerTimeouts,
    pub(crate) http_latency: super::metrics::http_latency::HttpLatency,
    pub(crate) http_error_log: kxed_utils::log_gate::KeyedLogWindow<Box<str>>,
    pub(crate) http_timeout_log: kxed_utils::log_gate::LogWindow,
    pub(crate) request_ids: super::request_id::RequestIdPrefix,
    pub(crate) app_version: Arc<str>,
    pub(crate) app_revision: Arc<str>,
    pub(super) http_operations_slots: Arc<tokio::sync::Semaphore>,
    pub(super) http_scrape_slots: Arc<tokio::sync::Semaphore>,
    pub(super) http_operations_admission_rejects: HttpRequestAdmissionRejects,
    pub(crate) process_outbound_bytes: Arc<tokio::sync::Semaphore>,
    /// 在途请求体字节预算，单位 `HTTP_BODY_BUDGET_UNIT`。
    pub(crate) http_body_bytes: Arc<crate::protocol::http::BodyBudget>,
    pub(crate) topics: TopicFanout,
    pub(crate) events: Arc<EventService>,
    pub(crate) http_connections: tokio_util::task::TaskTracker,
    pub(crate) http_lingers: tokio_util::task::TaskTracker,
    /// `ctx.after_response` 登记的任务：与连接同一个 HTTP drain 切片，停机错误里分开计数。
    pub(crate) http_after_response: tokio_util::task::TaskTracker,
    pub(crate) http_connection_cancel: tokio_util::sync::CancellationToken,
    pub(crate) shutdown_tx: watch::Sender<bool>,
    #[cfg(test)]
    pub(crate) shutdown_started: AtomicBool,
    pub(crate) tasks: Mutex<Vec<RuntimeTask>>,
    pub(crate) task_errors: Mutex<Vec<String>>,
    pub(crate) connections: Mutex<HashMap<u64, Weak<ConnInner>>>,
    pub(super) connection_counts: super::connection_count::ConnectionCounts,
    pub(crate) child_tasks: Mutex<ChildTaskRegistry>,
    pub(crate) completed_child_tasks: std::sync::atomic::AtomicUsize,
    pub(super) next_child_task: std::sync::atomic::AtomicU64,
    pub(crate) udp_bindings: UdpBindingRegistry,
    /// 按监听序号排列的出站队列；停机时整体清空，各监听的 writer 随之结束。
    pub(crate) udp_out: RwLock<Vec<Arc<DatagramSender>>>,
    pub(crate) udp_reply_amplification: std::sync::atomic::AtomicU64,
    pub(super) metrics_override: Option<MetricsRenderer>,
    pub(crate) remote_task_rejects: Arc<ReceiverRejectMetrics>,
    pub(crate) connection_push_rejects: Arc<ReceiverRejectMetrics>,
    pub(crate) udp_inbound: super::UdpInboundStats,
    pub(super) handler_panic: std::sync::atomic::AtomicU64,
}
