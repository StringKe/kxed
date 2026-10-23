use crate::durable::DurableRuntime;
use crate::entry::Entry;
use crate::handle::TaskControl;
use crate::registry::Registry;
use crate::runtime::{run_scheduler, RuntimeShared};
use crate::{
    CronPlacement, LocalCronPlacement, LocalTaskControlAdapter, MapReduceTask, MapTask, NormalTask,
    TaskControlAdapter, TaskHandle, TaskId, TaskLookupError, TaskRegisterError, TaskRegistryError,
    TaskSettings, TaskSettingsError, TaskSpec, TaskSubmitError,
};
use std::any::TypeId;
use std::marker::PhantomData;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::task::JoinHandle;

mod admission;
mod backlog;
mod census;
mod chain;
mod control;
mod cron;
mod dead;
mod inspect;
mod lifecycle;
#[cfg(feature = "storage-sql")]
mod outbox;
mod persistence;
mod remote;
mod submit_all;
#[cfg(test)]
mod tests;
pub use backlog::TaskBacklog;
pub(crate) use control::decode_typed;
pub use control::maintenance::{Maintenance, MaintenanceError, MaintenanceSnapshot};
pub use control::pending::PendingCancelReport;
pub(crate) use control::pending::MAX_PENDING_CANCEL;
pub use control::queues::{QueueControlError, QueueState};
use control::LocalControl;
#[cfg(feature = "fuzz")]
pub(crate) use control::{TaskCancelReply, TaskControlRequest, TaskResultReply, TaskStatusReply};
pub use dead::{
    DeadCensus, DeadLetter, DeadLetterCursor, DeadLetterFailure, DeadLetterPage, DeadLetterQuery,
    DeadLetterReplay, ParseDeadLetterCursorError,
};
pub use inspect::TaskInfo;
#[cfg(test)]
pub(crate) use lifecycle::SupervisorProbe;
pub(crate) use persistence::check_health as check_storage_health;

#[derive(Clone)]
pub struct TaskService {
    inner: Arc<ServiceInner>,
}

pub(super) struct ServiceInner {
    settings: Arc<TaskSettings>,
    registry: Arc<Registry>,
    pub(super) runtime: Arc<RuntimeShared>,
    /// 跨进程控制面。N=1 是 `LocalTaskControlAdapter`，`lookup_task` 因此在没有对端
    /// 时行为与历史版本一致，而不是多出一条空转的远端路径。
    control: Arc<dyn TaskControlAdapter>,
    scheduler: Mutex<Option<JoinHandle<()>>>,
    durable: OnceLock<DurableRuntime>,
    /// 声明在 `durable` 启动前安装，死信声明靠它在注册时判定存储模式。
    durable_storage: bool,
    /// 只有自建或经 `with_sql_storage` 传入的 SQL 存储能加入调用方事务。
    #[cfg(feature = "storage-sql")]
    sql: OnceLock<crate::storage::SqlTaskStore>,
    store_scope: OnceLock<crate::storage::TaskStoreScope>,
    /// 启动普查时没有声明或别名认领的未结束记录条数。
    unregistered_identities: std::sync::atomic::AtomicU64,
    /// 内存模式的控制行与刷新循环发布的维护快照。
    queue_control: control::rows::ControlState,
}

impl TaskService {
    pub fn new(settings: TaskSettings) -> Result<Self, TaskServiceError> {
        Self::with_adapter(settings, crate::InstalledTaskAdapter::local().inner())
    }

    /// 独立 assembly 也能复用业务服务；状态在执行时读取，不复制或序列化服务实例。
    pub fn with_app_state(
        settings: TaskSettings,
        state: kxed_core::plugin::AppState,
    ) -> Result<Self, TaskServiceError> {
        Self::with_host(
            settings,
            crate::InstalledTaskAdapter::local().inner(),
            Arc::new(LocalCronPlacement),
            Arc::new(LocalTaskControlAdapter),
            state,
            None,
            None,
        )
    }

    pub fn with_adapter(
        settings: TaskSettings,
        adapter: Arc<dyn crate::TaskRouteAdapter>,
    ) -> Result<Self, TaskServiceError> {
        Self::with_adapter_and_placement(settings, adapter, Arc::new(LocalCronPlacement))
    }

    /// facade 用它注入 Fabric 归属判定；测试用它注入受控 `CronPlacement` 观察
    /// `Owned` / `Foreign` / `Unavailable` 三种结果各自的行为。
    pub fn with_adapter_and_placement(
        settings: TaskSettings,
        adapter: Arc<dyn crate::TaskRouteAdapter>,
        cron_placement: Arc<dyn CronPlacement>,
    ) -> Result<Self, TaskServiceError> {
        Self::with_adapters(
            settings,
            adapter,
            cron_placement,
            Arc::new(LocalTaskControlAdapter),
        )
    }

    /// facade 另外用它注入跨进程控制面：非 coordinator 进程的 `lookup_task`、
    /// `status`、`result` 与 `cancel` 都经这条 SPI 打到 owner，`kxed-task`
    /// 全程不认识 NodeId。
    pub fn with_adapters(
        settings: TaskSettings,
        adapter: Arc<dyn crate::TaskRouteAdapter>,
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
        adapter: Arc<dyn crate::TaskRouteAdapter>,
        cron_placement: Arc<dyn CronPlacement>,
        control: Arc<dyn TaskControlAdapter>,
        state: kxed_core::plugin::AppState,
        store: Option<Arc<dyn crate::storage::TaskStore>>,
        activation: Option<kxed_core::plugin::PluginActivation>,
    ) -> Result<Self, TaskServiceError> {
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
        let service = Self {
            inner: Arc::new(ServiceInner {
                settings,
                registry,
                runtime,
                control,
                scheduler: Mutex::new(None),
                durable: OnceLock::new(),
                durable_storage: store.is_some(),
                #[cfg(feature = "storage-sql")]
                sql: OnceLock::new(),
                store_scope: OnceLock::new(),
                unregistered_identities: Default::default(),
                queue_control: Default::default(),
            }),
        };
        crate::validate_registry()?.install(&service)?;
        #[cfg(feature = "storage-sql")]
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

    /// 本进程 Task 执行面的当前负载：等待执行加正在执行。facade 周期性把它
    /// 发布到 mesh，负载选路才有真实输入，而不是所有进程恒为 0。
    pub fn queue_depth(&self) -> usize {
        self.inner.runtime.queue_depth()
    }

    pub fn render_metrics(&self) -> String {
        let degraded = self
            .inner
            .store_scope
            .get()
            .is_some_and(crate::storage::TaskStoreScope::is_degraded);
        let mut output = self.inner.runtime.render_metrics();
        crate::storage::scope::render_degraded(&mut output, degraded);
        census::render_unregistered(&mut output, self.unregistered_identities());
        output
    }

    pub fn idle_metrics() -> String {
        let mut output = crate::metrics::TaskMetrics::render_idle();
        crate::storage::scope::render_degraded(&mut output, false);
        census::render_unregistered(&mut output, 0);
        output
    }

    /// 拓扑判定的结果；gauge 每次渲染时读 latch 当前值，单进程后转为集群也会反映出来。
    pub(crate) fn attach_store_scope(&self, scope: crate::storage::TaskStoreScope) {
        let _ = self.inner.store_scope.set(scope);
    }

    pub(crate) fn attach_middleware(&self, chain: crate::middleware::Chain) {
        let _ = self.inner.runtime.middleware.set(chain);
    }

    /// 记一次拒绝再原样返回；`Submit` 在 `.await` 前就失败（键或 trigger 非法）时也经它计数。
    pub(crate) fn fail(&self, error: TaskSubmitError) -> TaskSubmitError {
        self.inner.runtime.metrics.record_reject(&error);
        error
    }

    fn check_storage<T: TaskSpec>(&self) -> Result<(), TaskRegisterError> {
        match T::storage_refusal() {
            Some(refused) if !self.inner.durable_storage => Err(refused),
            _ => Ok(()),
        }
    }

    pub fn register_normal<T: NormalTask>(&self) -> Result<(), TaskRegisterError> {
        self.check_storage::<T>()?;
        self.inner.registry.register_normal::<T>()?;
        let queue = self.inner.settings.routed_queue(T::NAME, T::QUEUE);
        if queue != crate::DEFAULT_TASK_QUEUE {
            let concurrency = self.inner.settings.queue_concurrency(queue);
            self.inner.runtime.queue_slots.declare(queue, concurrency);
        }
        Ok(())
    }

    pub fn register_map<T: MapTask>(&self) -> Result<(), TaskRegisterError> {
        self.check_storage::<T>()?;
        self.inner.registry.register_map::<T>()
    }

    pub fn register_map_reduce<T: MapReduceTask>(&self) -> Result<(), TaskRegisterError> {
        self.check_storage::<T>()?;
        self.inner.registry.register_map_reduce::<T>()
    }

    /// 不经 `AppCtx` 直接持有 service 的独立 assembly 用它提交，builder 与 `ctx.submit` 相同。
    pub fn submit<T: TaskSpec>(&self, task: T) -> crate::Submit<'static, T> {
        crate::Submit::new(Some(Arc::new(self.clone())), task)
    }

    /// 本进程不是 coordinator 时向其余成员问一轮，业务因此在任何进程上都用同
    /// 一个 `lookup_task` 拿到可用的 `TaskHandle`，而不是只能在接纳进程上读结果。
    pub async fn lookup_task<T: TaskSpec>(
        &self,
        id: impl crate::IntoTaskId,
    ) -> Result<TaskHandle<T>, TaskLookupError> {
        let id = id.into_task_id().map_err(TaskLookupError::InvalidId)?;
        if let Some(durable) = self.inner.durable.get() {
            return self.lookup_stored::<T>(durable, id).await;
        }
        let Some(entry) = self.inner.runtime.get(id) else {
            return self.lookup_remote::<T>(id).await;
        };
        if entry.kind != T::KEY || entry.type_id != TypeId::of::<T>() {
            return Err(TaskLookupError::TypeMismatch {
                expected_kind: T::KEY,
                actual_kind: entry.kind,
            });
        }
        if entry.name != T::NAME || entry.version != T::VERSION {
            return Err(TaskLookupError::SchemaMismatch {
                expected_name: T::NAME,
                actual_name: entry.name.to_owned(),
            });
        }
        Ok(self.make_handle(entry))
    }

    fn make_handle<T: TaskSpec>(&self, entry: Arc<Entry>) -> TaskHandle<T> {
        let id = entry.id;
        let control: Arc<dyn TaskControl<T>> = Arc::new(LocalControl::<T> {
            owner: self.inner.clone(),
            entry,
            marker: PhantomData,
        });
        TaskHandle::new(id, control)
    }
}

pub(crate) fn next_id() -> TaskId {
    TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes())
}

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskServiceError {
    #[error("{0}")]
    Settings(#[source] TaskSettingsError),
    #[error("{0}")]
    Registry(#[source] TaskRegistryError),
    #[error("TaskService requires a Tokio runtime")]
    RuntimeUnavailable,
    #[error("{0}")]
    Storage(#[source] crate::storage::TaskStoreError),
    /// 配置了却没有任何 `#[task(queue = ..)]` 用到的队列，多半是拼错了名字。
    #[error("tasks.queues configures queue `{0}`, but no #[task(queue = \"{0}\")] declares it; fix the name or remove the entry")]
    UndeclaredQueue(String),
    /// `tasks.routes` 的声明名不是本 binary 的 Normal `#[task]`，或目标队列没有任何声明用到。
    #[error("tasks.routes routes `{task}` to queue `{queue}`, but `{task}` must name a Normal #[task] in this binary and `{queue}` must be `default` or a queue some #[task(queue = \"..\")] declares; fix the entry or remove it")]
    UndeclaredRoute { task: String, queue: String },
}

impl From<TaskSettingsError> for TaskServiceError {
    fn from(error: TaskSettingsError) -> Self {
        Self::Settings(error)
    }
}

impl From<TaskRegistryError> for TaskServiceError {
    fn from(error: TaskRegistryError) -> Self {
        Self::Registry(error)
    }
}
