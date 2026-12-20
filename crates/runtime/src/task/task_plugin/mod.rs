use crate::task::{
    CronPlacement, LocalCronPlacement, LocalTaskControlAdapter, TaskControlAdapter,
    TaskRouteAdapter, TaskService, TaskSettings,
};
use std::sync::Arc;

mod budget;
mod encryption;
mod lifecycle;
mod maintenance;
mod middleware;
mod scope;
#[cfg(all(test, feature = "task-sqlite"))]
mod tests;

/// 后台任务与 Cron 定时调度的生命周期插件，负责存储连接、声明校验、调度器监管与停机排空。
pub struct TaskPlugin {
    settings: TaskSettings,
    drain_timeout: std::time::Duration,
    adapter: Arc<dyn TaskRouteAdapter>,
    cron_placement: Arc<dyn CronPlacement>,
    control: Arc<dyn TaskControlAdapter>,
    service: Option<TaskService>,
    supervisor_draining: tokio_util::sync::CancellationToken,
    store: Option<Arc<dyn crate::task::storage::TaskStore>>,
    maintenance: maintenance::Fallback,
    middleware: Vec<Arc<dyn crate::task::TaskMiddleware>>,
    #[cfg(feature = "task-sql")]
    sql: Option<crate::task::storage::SqlTaskStoreConfig>,
    #[cfg(feature = "task-sql")]
    tables: Option<crate::task::storage::TaskTables>,
    #[cfg(feature = "task-sql")]
    table_error: Option<crate::task::storage::TaskStoreError>,
    #[cfg(feature = "task-sql")]
    owned_store: Option<crate::task::storage::SqlTaskStore>,
    #[cfg(feature = "task-redis")]
    redis: Option<crate::task::storage::RedisTaskStoreConfig>,
    #[cfg(feature = "task-redis")]
    owned_redis: Option<crate::task::storage::RedisTaskStore>,
}

impl TaskPlugin {
    /// 使用给定的 [`TaskSettings`] 创建默认运行于进程内的 `TaskPlugin`。
    pub fn new(settings: TaskSettings) -> Self {
        Self {
            settings,
            drain_timeout: budget::DEFAULT_TASK_DRAIN_CAP,
            adapter: crate::task::InstalledTaskAdapter::local().inner(),
            cron_placement: Arc::new(LocalCronPlacement),
            control: Arc::new(LocalTaskControlAdapter),
            service: None,
            supervisor_draining: tokio_util::sync::CancellationToken::new(),
            store: None,
            maintenance: maintenance::Fallback::None,
            middleware: Vec::new(),
            #[cfg(feature = "task-sql")]
            sql: None,
            #[cfg(feature = "task-sql")]
            tables: None,
            #[cfg(feature = "task-sql")]
            table_error: None,
            #[cfg(feature = "task-sql")]
            owned_store: None,
            #[cfg(feature = "task-redis")]
            redis: None,
            #[cfg(feature = "task-redis")]
            owned_redis: None,
        }
    }

    /// 注入跨进程任务执行路由适配器。
    pub fn with_adapter(mut self, adapter: Arc<dyn TaskRouteAdapter>) -> Self {
        self.adapter = adapter;
        self
    }

    /// 注入自定义持久化 [`TaskStore`](crate::task::storage::TaskStore) 实例。
    pub fn with_storage(mut self, store: Arc<dyn crate::task::storage::TaskStore>) -> Self {
        #[cfg(feature = "task-sql")]
        {
            self.sql = None;
        }
        #[cfg(feature = "task-redis")]
        {
            self.redis = None;
        }
        self.store = Some(store);
        self
    }

    /// 配置由插件托管连接生命周期的 SQL 任务存储。
    #[cfg(feature = "task-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "task-sql")))]
    pub fn with_sql_storage(mut self, config: crate::task::storage::SqlTaskStoreConfig) -> Self {
        #[cfg(feature = "task-redis")]
        {
            self.redis = None;
        }
        self.sql = Some(config);
        self.store = None;
        self
    }

    /// 为插件托管的 SQL 任务存储（含维护控制表）按前缀派生 6 张表名。
    #[cfg(feature = "task-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "task-sql")))]
    pub fn with_table_prefix(mut self, prefix: impl AsRef<str>) -> Self {
        match crate::task::storage::TaskTables::with_prefix(prefix) {
            Ok(tables) => {
                self.tables = Some(tables);
                self.table_error = None;
            }
            Err(error) => {
                self.tables = None;
                self.table_error = Some(error);
            }
        }
        self
    }

    /// 为插件托管的 SQL 任务存储（含维护控制表）逐表覆写 6 张表名。
    #[cfg(feature = "task-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "task-sql")))]
    pub fn with_tables(mut self, tables: crate::task::storage::TaskTables) -> Self {
        self.tables = Some(tables);
        self.table_error = None;
        self
    }

    /// 配置由插件托管连接生命周期的 Redis 任务存储。
    #[cfg(feature = "task-redis")]
    #[cfg_attr(docsrs, doc(cfg(feature = "task-redis")))]
    pub fn with_redis_storage(
        mut self,
        config: crate::task::storage::RedisTaskStoreConfig,
    ) -> Self {
        #[cfg(feature = "task-sql")]
        {
            self.sql = None;
        }
        self.redis = Some(config);
        self.store = None;
        self
    }

    /// 注入显式内存模式下的 Cron 计划归属判定器；持久化模式下由存储事务协调归属。
    pub fn with_cron_placement(mut self, cron_placement: Arc<dyn CronPlacement>) -> Self {
        self.cron_placement = cron_placement;
        self
    }

    /// 注入跨进程任务控制与存储变更通知适配器。
    pub fn with_control_adapter(mut self, control: Arc<dyn TaskControlAdapter>) -> Self {
        self.control = control;
        self
    }

    /// 配置停机阶段等待在途后台任务优雅排空的上限；仍受剩余停机总预算与租约归还余量约束。
    pub fn with_drain_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.drain_timeout = timeout;
        self
    }

    /// 自建 SQL 存储已在 `connect` 阶段按 `startup_timeout` 完成全表探活，`start` 跳过重复扫描。
    fn checked_on_connect(&self) -> bool {
        #[cfg(feature = "task-sql")]
        {
            self.owned_store.is_some()
        }
        #[cfg(not(feature = "task-sql"))]
        {
            false
        }
    }

    /// 校验运行配置与全局任务声明表，供 `build` 与配置预检共用。
    pub(crate) fn check_settings(&self) -> kxed_core::plugin::PluginResult {
        if self.durable() {
            self.settings.validate_durable()
        } else {
            self.settings.validate()
        }
        .map_err(|error| error.to_string())?;
        #[cfg(feature = "task-sql")]
        if let Some(error) = &self.table_error {
            return Err(error.to_string().into());
        }
        #[cfg(feature = "task-sql")]
        if let Some(tables) = &self.tables {
            tables.validate().map_err(|error| error.to_string())?;
        }
        #[cfg(feature = "task-sql")]
        if let Some(config) = &self.sql {
            config.validate().map_err(|error| error.to_string())?;
        }
        #[cfg(feature = "task-redis")]
        if let Some(config) = &self.redis {
            config.validate().map_err(|error| error.to_string())?;
        }
        let tasks = crate::task::validate_registry().map_err(|error| error.to_string())?;
        if !self.durable() {
            tasks
                .refuse_without_storage()
                .map_err(|error| error.to_string())?;
        }
        tasks
            .check_queues(&self.settings)
            .map_err(|error| error.to_string().into())
    }
}
