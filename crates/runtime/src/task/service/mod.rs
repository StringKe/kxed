use crate::task::durable::DurableRuntime;
use crate::task::registry::Registry;
use crate::task::runtime::{RuntimeShared, run_scheduler};
use crate::task::{
    CronPlacement, LocalCronPlacement, LocalTaskControlAdapter, TaskControlAdapter, TaskId,
    TaskSettings, TaskSubmitError,
};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::task::JoinHandle;

mod admission;
mod backlog;
mod census;
mod chain;
mod control;
mod cron;
pub(crate) mod dead;
mod error;
mod handle;
mod inspect;
mod lifecycle;
#[cfg(feature = "task-sql")]
mod outbox;
mod persistence;
mod register;
mod remote;
mod submit_all;
#[cfg(test)]
mod tests;
pub use backlog::TaskBacklog;
pub(crate) use control::decode_typed;
pub use control::maintenance::{Maintenance, MaintenanceError, MaintenanceSnapshot};
pub(crate) use control::pending::MAX_PENDING_CANCEL;
pub use control::pending::PendingCancelReport;
pub use control::queues::{QueueControlError, QueueState};
#[cfg(feature = "fuzz")]
pub(crate) use control::{TaskCancelReply, TaskControlRequest, TaskResultReply, TaskStatusReply};
pub use dead::{
    DeadCensus, DeadLetter, DeadLetterCursor, DeadLetterFailure, DeadLetterPage, DeadLetterQuery,
    DeadLetterReplay, ParseDeadLetterCursorError,
};
pub use error::TaskServiceError;
pub use inspect::TaskInfo;
#[cfg(test)]
pub(crate) use lifecycle::SupervisorProbe;
pub use lifecycle::TaskDrainStatus;
pub(crate) use persistence::check_health as check_storage_health;

/// 后台任务与 Cron 调度的核心门面服务，提供提交、查询、取消、队列控制、死信管理、维护快照与指标渲染接口。
#[derive(Clone)]
pub struct TaskService {
    inner: Arc<ServiceInner>,
}

type CronDisplayMap = std::collections::HashMap<(String, String), (Option<String>, Option<String>)>;

pub(super) struct ServiceInner {
    settings: Arc<TaskSettings>,
    registry: Arc<Registry>,
    pub(super) runtime: Arc<RuntimeShared>,
    /// 跨进程控制适配器；单进程装配下使用 `LocalTaskControlAdapter` 直接在本地完成查询与取消。
    control: Arc<dyn TaskControlAdapter>,
    scheduler: Mutex<Option<JoinHandle<()>>>,
    durable: OnceLock<DurableRuntime>,
    /// 声明在 `durable` 启动前安装，死信声明靠它在注册时判定存储模式。
    durable_storage: bool,
    /// 只有自建或经 `with_sql_storage` 传入的 SQL 存储能加入调用方事务。
    #[cfg(feature = "task-sql")]
    sql: OnceLock<crate::task::storage::SqlTaskStore>,
    store_scope: OnceLock<crate::task::storage::TaskStoreScope>,
    /// 启动普查时没有声明或别名认领的未结束记录条数。
    unregistered_identities: std::sync::atomic::AtomicU64,
    /// 内存模式的控制行与刷新循环发布的维护快照。
    queue_control: control::rows::ControlState,
    /// 应用声明式 Cron 注册的可选展示名与说明，键为 `(task_name, schedule_name)`。
    cron_display: std::sync::RwLock<CronDisplayMap>,
}

#[derive(Default)]
pub(crate) struct MaintenanceSource {
    pub(crate) file: Option<std::path::PathBuf>,
    pub(crate) store: Option<Arc<dyn crate::task::storage::TaskStore>>,
}

pub(crate) struct HostConfig {
    pub(crate) settings: TaskSettings,
    pub(crate) adapter: Arc<dyn crate::task::TaskRouteAdapter>,
    pub(crate) cron_placement: Arc<dyn CronPlacement>,
    pub(crate) control: Arc<dyn TaskControlAdapter>,
    pub(crate) state: kxed_core::plugin::AppState,
    pub(crate) store: Option<Arc<dyn crate::task::storage::TaskStore>>,
    pub(crate) activation: Option<kxed_core::plugin::PluginActivation>,
    pub(crate) maintenance: MaintenanceSource,
}

impl TaskService {
    pub fn new(settings: TaskSettings) -> Result<Self, TaskServiceError> {
        Self::with_adapter(settings, crate::task::InstalledTaskAdapter::local().inner())
    }

    /// 独立 assembly 也能复用业务服务；状态在执行时读取，不复制或序列化服务实例。
    pub fn with_app_state(
        settings: TaskSettings,
        state: kxed_core::plugin::AppState,
    ) -> Result<Self, TaskServiceError> {
        Self::with_host(
            settings,
            crate::task::InstalledTaskAdapter::local().inner(),
            Arc::new(LocalCronPlacement),
            Arc::new(LocalTaskControlAdapter),
            state,
            None,
            None,
        )
    }

    pub fn with_adapter(
        settings: TaskSettings,
        adapter: Arc<dyn crate::task::TaskRouteAdapter>,
    ) -> Result<Self, TaskServiceError> {
        Self::with_adapter_and_placement(settings, adapter, Arc::new(LocalCronPlacement))
    }

    /// 注入跨进程路由与显式内存 Cron 归属判定器。
    pub fn with_adapter_and_placement(
        settings: TaskSettings,
        adapter: Arc<dyn crate::task::TaskRouteAdapter>,
        cron_placement: Arc<dyn CronPlacement>,
    ) -> Result<Self, TaskServiceError> {
        Self::with_adapters(
            settings,
            adapter,
            cron_placement,
            Arc::new(LocalTaskControlAdapter),
        )
    }

    /// 注入执行路由、Cron 归属判定与跨进程控制适配器，使非协调节点可通过宿主 SPI 将状态查询与取消转发至持有节点。
    pub fn with_adapters(
        settings: TaskSettings,
        adapter: Arc<dyn crate::task::TaskRouteAdapter>,
        cron_placement: Arc<dyn CronPlacement>,
        control: Arc<dyn TaskControlAdapter>,
    ) -> Result<Self, TaskServiceError> {
        Self::with_host(
            settings,
            adapter,
            cron_placement,
            control,
            Default::default(),
            None,
            None,
        )
    }

    pub(crate) fn with_host(
        settings: TaskSettings,
        adapter: Arc<dyn crate::task::TaskRouteAdapter>,
        cron_placement: Arc<dyn CronPlacement>,
        control: Arc<dyn TaskControlAdapter>,
        state: kxed_core::plugin::AppState,
        store: Option<Arc<dyn crate::task::storage::TaskStore>>,
        activation: Option<kxed_core::plugin::PluginActivation>,
    ) -> Result<Self, TaskServiceError> {
        Self::from_host_config(HostConfig {
            settings,
            adapter,
            cron_placement,
            control,
            state,
            store,
            activation,
            maintenance: MaintenanceSource::default(),
        })
    }

    pub(crate) fn from_host_config(host: HostConfig) -> Result<Self, TaskServiceError> {
        let HostConfig {
            settings,
            adapter,
            cron_placement,
            control,
            state,
            store,
            activation,
            maintenance,
        } = host;
        if store.is_some() {
            settings.validate_durable()?;
        } else {
            settings.validate()?;
        }
        let handle = tokio::runtime::Handle::try_current()
            .map_err(|_| TaskServiceError::RuntimeUnavailable)?;
        let settings = Arc::new(settings);
        let runtime = RuntimeShared::new(settings.clone(), adapter, cron_placement, state);
        if let Some(activation) = activation {
            let _ = runtime.activation.set(activation);
        }
        let registry = Arc::new(Registry::routed(&settings.routes));
        let queue_control = control::rows::ControlState::default();
        if let Some(path) = maintenance.file {
            let _ = queue_control.maintenance_file.set(path);
        }
        if let Some(shared) = maintenance.store {
            let _ = queue_control.shared.set(shared);
        }
        let service = Self {
            inner: Arc::new(ServiceInner {
                settings,
                registry,
                runtime,
                control,
                scheduler: Mutex::new(None),
                durable: OnceLock::new(),
                durable_storage: store.is_some(),
                #[cfg(feature = "task-sql")]
                sql: OnceLock::new(),
                store_scope: OnceLock::new(),
                unregistered_identities: Default::default(),
                queue_control,
                cron_display: std::sync::RwLock::new(std::collections::HashMap::new()),
            }),
        };
        crate::task::validate_registry()?.install(&service)?;
        #[cfg(feature = "task-sql")]
        if let Some(sql) = store.as_ref().and_then(|store| store.sql_store()) {
            let _ = service.inner.sql.set(sql);
        }
        if let Some(store) = store {
            let _ = service.inner.durable.set(DurableRuntime::start(
                store,
                service.inner.runtime.clone(),
                service.inner.registry.clone(),
                service.inner.control.clone(),
            ));
        }
        let task_runtime = service.inner.runtime.clone();
        let scheduler = handle.spawn(run_scheduler(task_runtime));
        *service
            .inner
            .scheduler
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(scheduler);
        service.spawn_queue_control();
        Ok(service)
    }

    pub fn settings(&self) -> &TaskSettings {
        &self.inner.settings
    }

    /// 返回当前进程执行面负载（待执行与运行中任务总数），供宿主广播负载快照以参与路由决策。
    pub fn queue_depth(&self) -> usize {
        self.inner.runtime.queue_depth()
    }

    pub fn render_metrics(&self) -> String {
        let degraded = self
            .inner
            .store_scope
            .get()
            .is_some_and(crate::task::storage::TaskStoreScope::is_degraded);
        let mut output = self.inner.runtime.render_metrics();
        crate::task::storage::scope::render_degraded(&mut output, degraded);
        census::render_unregistered(&mut output, self.unregistered_identities());
        output
    }

    pub fn idle_metrics() -> String {
        let mut output = crate::task::metrics::TaskMetrics::render_idle();
        crate::task::storage::scope::render_degraded(&mut output, false);
        census::render_unregistered(&mut output, 0);
        output
    }

    /// 拓扑判定的结果；gauge 每次渲染时读 latch 当前值，单进程后转为集群也会反映出来。
    pub(crate) fn attach_store_scope(&self, scope: crate::task::storage::TaskStoreScope) {
        let _ = self.inner.store_scope.set(scope);
    }

    pub(crate) fn attach_middleware(&self, chain: crate::task::middleware::Chain) {
        let _ = self.inner.runtime.middleware.set(chain);
    }

    /// 记一次拒绝再原样返回；`Submit` 在 `.await` 前就失败（键或 trigger 非法）时也经它计数。
    pub(crate) fn fail(&self, error: TaskSubmitError) -> TaskSubmitError {
        self.inner.runtime.metrics.record_reject(&error);
        error
    }

    /// 登记声明式 Cron 的展示名与说明，供运维查询视图按 `(task, name)` 回填。
    pub fn register_cron_display(
        &self,
        task: &str,
        name: &str,
        label: Option<&str>,
        description: Option<&str>,
    ) {
        let label = label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let description = description
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let mut guard = self
            .inner
            .cron_display
            .write()
            .unwrap_or_else(|error| error.into_inner());
        if label.is_none() && description.is_none() {
            guard.remove(&(task.to_owned(), name.to_owned()));
        } else {
            guard.insert((task.to_owned(), name.to_owned()), (label, description));
        }
    }

    /// 登记声明式 Cron 的心跳 slug：对应计划触发的任务每次成功完成时写出结构化 `heartbeat` 日志。
    pub fn register_cron_heartbeat(&self, id: crate::task::CronScheduleId, slug: &str) {
        self.inner.runtime.register_cron_heartbeat(id, slug);
    }

    #[cfg(test)]
    pub(crate) fn cron_heartbeat(&self, id: crate::task::CronScheduleId) -> Option<String> {
        self.inner.runtime.cron_heartbeat(id)
    }

    pub(crate) fn cron_display(
        &self,
        task: &str,
        name: Option<&str>,
    ) -> (Option<String>, Option<String>) {
        let key_name = name.unwrap_or(task);
        let guard = self
            .inner
            .cron_display
            .read()
            .unwrap_or_else(|error| error.into_inner());
        guard
            .get(&(task.to_owned(), key_name.to_owned()))
            .cloned()
            .unwrap_or((None, None))
    }
}

pub(crate) fn next_id() -> TaskId {
    TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes())
}
