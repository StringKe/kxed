use crate::storage::{TaskStoreLocality, TaskStoreScope};
use crate::{
    CronPlacement, LocalCronPlacement, LocalTaskControlAdapter, TaskControlAdapter,
    TaskRouteAdapter, TaskService, TaskSettings,
};
use budget::{drain_budget, shutdown_budget, RESIDUAL_DRAIN_FLOOR, RESIDUAL_DRAIN_FRACTION};
#[cfg(any(feature = "storage-sql", feature = "storage-redis"))]
use budget::{STORE_CLOSE_FLOOR, STORE_CLOSE_FRACTION};
use kxed_core::ProcessTopology;
use std::sync::Arc;

mod budget;

pub struct TaskPlugin {
    settings: TaskSettings,
    adapter: Arc<dyn TaskRouteAdapter>,
    cron_placement: Arc<dyn CronPlacement>,
    control: Arc<dyn TaskControlAdapter>,
    service: Option<TaskService>,
    supervisor_draining: tokio_util::sync::CancellationToken,
    store: Option<Arc<dyn crate::storage::TaskStore>>,
    #[cfg(feature = "storage-sql")]
    sql: Option<crate::storage::SqlTaskStoreConfig>,
    #[cfg(feature = "storage-sql")]
    owned_store: Option<crate::storage::SqlTaskStore>,
    #[cfg(feature = "storage-redis")]
    redis: Option<crate::storage::RedisTaskStoreConfig>,
    #[cfg(feature = "storage-redis")]
    owned_redis: Option<crate::storage::RedisTaskStore>,
}

impl TaskPlugin {
    pub fn new(settings: TaskSettings) -> Self {
        Self {
            settings,
            adapter: crate::InstalledTaskAdapter::local().inner(),
            cron_placement: Arc::new(LocalCronPlacement),
            control: Arc::new(LocalTaskControlAdapter),
            service: None,
            supervisor_draining: tokio_util::sync::CancellationToken::new(),
            store: None,
            #[cfg(feature = "storage-sql")]
            sql: None,
            #[cfg(feature = "storage-sql")]
            owned_store: None,
            #[cfg(feature = "storage-redis")]
            redis: None,
            #[cfg(feature = "storage-redis")]
            owned_redis: None,
        }
    }

    pub fn with_adapter(mut self, adapter: Arc<dyn TaskRouteAdapter>) -> Self {
        self.adapter = adapter;
        self
    }

    pub fn with_storage(mut self, store: Arc<dyn crate::storage::TaskStore>) -> Self {
        #[cfg(feature = "storage-sql")]
        {
            self.sql = None;
        }
        #[cfg(feature = "storage-redis")]
        {
            self.redis = None;
        }
        self.store = Some(store);
        self
    }

    #[cfg(feature = "storage-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
    pub fn with_sql_storage(mut self, config: crate::storage::SqlTaskStoreConfig) -> Self {
        #[cfg(feature = "storage-redis")]
        {
            self.redis = None;
        }
        self.sql = Some(config);
        self.store = None;
        self
    }

    #[cfg(feature = "storage-redis")]
    #[cfg_attr(docsrs, doc(cfg(feature = "storage-redis")))]
    pub fn with_redis_storage(mut self, config: crate::storage::RedisTaskStoreConfig) -> Self {
        #[cfg(feature = "storage-sql")]
        {
            self.sql = None;
        }
        self.redis = Some(config);
        self.store = None;
        self
    }

    /// 内存模式需要宿主提供计划归属；持久 Cron 由数据库事务协调。
    pub fn with_cron_placement(mut self, cron_placement: Arc<dyn CronPlacement>) -> Self {
        self.cron_placement = cron_placement;
        self
    }

    /// 内存句柄控制与持久存储变更提示由宿主注入，使 Task 无需依赖 Fabric。
    pub fn with_control_adapter(mut self, control: Arc<dyn TaskControlAdapter>) -> Self {
        self.control = control;
        self
    }

    /// 自建 SQL 存储在 connect 内已按 `startup_timeout` 读完整表做过健康检查，
    /// start 再扫一遍只会让大表上的启动时间翻倍。
    fn checked_on_connect(&self) -> bool {
        #[cfg(feature = "storage-sql")]
        {
            self.owned_store.is_some()
        }
        #[cfg(not(feature = "storage-sql"))]
        {
            false
        }
    }

    fn durable(&self) -> bool {
        #[cfg(feature = "storage-sql")]
        if self.sql.is_some() {
            return true;
        }
        #[cfg(feature = "storage-redis")]
        if self.redis.is_some() {
            return true;
        }
        self.store.is_some()
    }

    /// 返回存储位置与是否已承认按进程分裂；只有自建 SQL 存储带承认位。
    fn locality(&self) -> (TaskStoreLocality, bool) {
        #[cfg(feature = "storage-sql")]
        if let Some(config) = &self.sql {
            return (config.locality(), config.allow_process_local_in_cluster);
        }
        #[cfg(feature = "storage-redis")]
        if self.redis.is_some() {
            return (TaskStoreLocality::Shared, false);
        }
        if self.store.is_some() {
            (TaskStoreLocality::CallerDefined, false)
        } else {
            (TaskStoreLocality::Memory, false)
        }
    }

    /// standalone 与 harness 没有 facade 注入的拓扑，按单进程判定。
    fn store_scope(&self, ctx: &kxed_core::plugin::PluginStart) -> TaskStoreScope {
        let topology = ctx
            .app_state()
            .get::<ProcessTopology>()
            .map(|topology| topology.as_ref().clone())
            .unwrap_or_else(ProcessTopology::single_process);
        let (locality, acknowledged) = self.locality();
        TaskStoreScope::evaluate(locality, &topology, acknowledged)
    }
}

impl kxed_core::plugin::Plugin for TaskPlugin {
    fn build(
        &mut self,
        _ctx: &mut kxed_core::plugin::PluginBuild,
    ) -> kxed_core::plugin::PluginResult {
        if self.durable() {
            self.settings.validate_durable()
        } else {
            self.settings.validate()
        }
        .map_err(|error| error.to_string())?;
        #[cfg(feature = "storage-sql")]
        if let Some(config) = &self.sql {
            config.validate().map_err(|error| error.to_string())?;
        }
        #[cfg(feature = "storage-redis")]
        if let Some(config) = &self.redis {
            config.validate().map_err(|error| error.to_string())?;
        }
        crate::validate_registry().map_err(|error| error.to_string())?;
        Ok(())
    }

    /// handler 必须在所有 plugin 进入 shutdown 前退出，否则业务服务可能先关闭连接池。
    /// drain 自己限制等待窗口，外层不能在 abort 与 join 之间丢弃清理 future。
    fn cleanup_barrier(&self) -> kxed_core::plugin::CleanupBarrier {
        kxed_core::plugin::CleanupBarrier::Drain
    }

    fn start<'a>(
        &'a mut self,
        ctx: kxed_core::plugin::PluginStart,
    ) -> kxed_core::plugin::PluginFuture<'a> {
        Box::pin(async move {
            #[cfg(feature = "storage-sql")]
            if let Some(config) = &mut self.sql {
                config.actor_id = ctx
                    .config::<kxed_core::audit::AuditConfig>()?
                    .actor_id_kind();
                let store = crate::storage::SqlTaskStore::connect(config)
                    .await
                    .map_err(|error| error.to_string())?;
                self.store = Some(Arc::new(store.clone()));
                self.owned_store = Some(store);
            }
            #[cfg(feature = "storage-redis")]
            if let Some(config) = &mut self.redis {
                config.actor_id = ctx
                    .config::<kxed_core::audit::AuditConfig>()?
                    .actor_id_kind();
                let store = crate::storage::RedisTaskStore::connect(config.clone())
                    .await
                    .map_err(|error| error.to_string())?;
                self.store = Some(Arc::new(store.clone()));
                self.owned_redis = Some(store);
            }
            if let Some(store) = self.store.as_ref().filter(|_| !self.checked_on_connect()) {
                crate::service::check_storage_health(&self.settings, store)
                    .await
                    .map_err(|error| error.to_string())?;
            }
            let service = TaskService::with_host(
                self.settings.clone(),
                self.adapter.clone(),
                self.cron_placement.clone(),
                self.control.clone(),
                ctx.app_state(),
                self.store.clone(),
                Some(ctx.activation()),
            )
            .map_err(|error| error.to_string())?;
            #[cfg(feature = "storage-sql")]
            if let Some(store) = &self.owned_store {
                service.attach_sql_store(store.clone());
            }
            let scope = self.store_scope(&ctx);
            service.attach_store_scope(scope.clone());
            let provided = ctx
                .provide(scope)
                .and_then(|_| ctx.provide(service.clone()));
            if let Err(error) = provided {
                let cleanup = service.shutdown().await;
                return match cleanup {
                    Ok(()) => Err(error),
                    Err(cleanup) => Err(format!("{error}; Task cleanup failed: {cleanup}").into()),
                };
            }
            self.service = Some(service.clone());
            ctx.spawn(
                "scheduler-supervisor",
                service.supervise(ctx.stop_token(), self.supervisor_draining.clone()),
            )?;
            Ok(())
        })
    }

    fn begin_drain<'a>(
        &'a mut self,
        _ctx: kxed_core::plugin::PluginDrain,
    ) -> kxed_core::plugin::PluginFuture<'a> {
        Box::pin(async move {
            self.supervisor_draining.cancel();
            Ok(())
        })
    }

    fn drain<'a>(
        &'a mut self,
        ctx: kxed_core::plugin::PluginDrain,
    ) -> kxed_core::plugin::PluginFuture<'a> {
        Box::pin(async move {
            if let Some(service) = &self.service {
                // drain 超时后仍为一次 release 往返留出预留，并为其后 plugin 留出四分之一总窗口（至少 1s）；
                // 两份各不超过剩余预算的一半，否则 drain 窗口为 0，结算后 dispatcher 自己的空领取也会被判超时。
                let residual = ctx
                    .slice(RESIDUAL_DRAIN_FRACTION, RESIDUAL_DRAIN_FLOOR)
                    .min(ctx.remaining() / 2);
                let reserve = service.shutdown_reserve(ctx.remaining());
                let drain = service
                    .drain_for(drain_budget(ctx.remaining(), residual, reserve))
                    .await;
                let shutdown = service
                    .shutdown_for(shutdown_budget(ctx.remaining(), residual, reserve))
                    .await;
                return match (drain, shutdown) {
                    (Ok(()), Ok(())) => Ok(()),
                    (Err(error), Ok(())) => Err(format!("Task drain failed: {error}").into()),
                    (Ok(()), Err(error)) => Err(format!("Task cleanup failed: {error}").into()),
                    (Err(drain), Err(shutdown)) => Err(format!(
                        "Task drain failed: {drain}; cleanup failed: {shutdown}"
                    )
                    .into()),
                };
            }
            Ok(())
        })
    }

    fn shutdown<'a>(
        &'a mut self,
        ctx: kxed_core::plugin::PluginShutdown,
    ) -> kxed_core::plugin::PluginFuture<'a> {
        Box::pin(async move {
            let result = if let Some(service) = self.service.take() {
                service
                    .shutdown_for(ctx.remaining())
                    .await
                    .map_err(|error| error.to_string())
            } else {
                Ok(())
            };
            #[cfg(feature = "storage-redis")]
            if let Some(store) = self.owned_redis.take() {
                self.store = None;
                let close = store
                    .close_for(ctx.slice(STORE_CLOSE_FRACTION, STORE_CLOSE_FLOOR))
                    .await
                    .map_err(|error| error.to_string());
                return match (result, close) {
                    (Ok(()), Ok(())) => Ok(()),
                    (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error.into()),
                    (Err(task), Err(storage)) => Err(format!("{task}; {storage}").into()),
                };
            }
            #[cfg(feature = "storage-sql")]
            if let (Some(store), Some(config)) = (self.owned_store.take(), &self.sql) {
                self.store = None;
                // 关池要等在途的回池探测让出连接，探测最迟在 `connect_timeout` 后断开。
                let budget = ctx
                    .slice(STORE_CLOSE_FRACTION, STORE_CLOSE_FLOOR)
                    .max(config.connect_timeout + STORE_CLOSE_FLOOR)
                    .min(ctx.remaining());
                let close = tokio::time::timeout(budget, store.close())
                    .await
                    .map_err(|_| "Task storage close timed out".to_owned())
                    .and_then(|result| result.map_err(|error| error.to_string()));
                return match (result, close) {
                    (Ok(()), Ok(())) => Ok(()),
                    (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error.into()),
                    (Err(task), Err(storage)) => Err(format!("{task}; {storage}").into()),
                };
            }
            result.map_err(Into::into)
        })
    }
}
