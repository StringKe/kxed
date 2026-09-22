use crate::{
    CronPlacement, LocalCronPlacement, LocalTaskControlAdapter, TaskControlAdapter,
    TaskRouteAdapter, TaskService, TaskSettings,
};
use std::sync::Arc;

pub struct TaskPlugin {
    settings: TaskSettings,
    adapter: Arc<dyn TaskRouteAdapter>,
    cron_placement: Arc<dyn CronPlacement>,
    control: Arc<dyn TaskControlAdapter>,
    service: Option<TaskService>,
    store: Option<Arc<dyn crate::storage::TaskStore>>,
}

impl TaskPlugin {
    pub fn new(settings: TaskSettings) -> Self {
        Self {
            settings,
            adapter: crate::InstalledTaskAdapter::local().inner(),
            cron_placement: Arc::new(LocalCronPlacement),
            control: Arc::new(LocalTaskControlAdapter),
            service: None,
            store: None,
        }
    }

    pub fn with_adapter(mut self, adapter: Arc<dyn TaskRouteAdapter>) -> Self {
        self.adapter = adapter;
        self
    }

    pub fn with_storage(mut self, store: Arc<dyn crate::storage::TaskStore>) -> Self {
        self.store = Some(store);
        self
    }

    /// N>1 facade 用它注入 HRW 归属判定；不设置时恒 `LocalCronPlacement`，
    /// 行为与不接入 Fabric 的历史版本一致。
    pub fn with_cron_placement(mut self, cron_placement: Arc<dyn CronPlacement>) -> Self {
        self.cron_placement = cron_placement;
        self
    }

    /// N>1 facade 用它注入跨进程控制面；不设置时恒 `LocalTaskControlAdapter`，
    /// `lookup` 在没有对端时的行为与历史版本一致。
    pub fn with_control_adapter(mut self, control: Arc<dyn TaskControlAdapter>) -> Self {
        self.control = control;
        self
    }
}

impl kxed_core::plugin::Plugin for TaskPlugin {
    fn build(
        &mut self,
        _ctx: &mut kxed_core::plugin::PluginBuild,
    ) -> kxed_core::plugin::PluginResult {
        self.settings
            .validate()
            .map_err(|error| error.to_string())?;
        if self.store.is_some() {
            self.settings
                .validate_storage()
                .map_err(|error| error.to_string())?;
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
            if let Some(store) = &self.store {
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
            if let Err(error) = ctx.provide(service.clone()) {
                let cleanup = service.shutdown().await;
                return match cleanup {
                    Ok(()) => Err(error),
                    Err(cleanup) => Err(format!("{error}; Task cleanup failed: {cleanup}").into()),
                };
            }
            self.service = Some(service.clone());
            ctx.spawn("scheduler-supervisor", service.supervise(ctx.stop_token()))?;
            Ok(())
        })
    }

    fn drain<'a>(
        &'a mut self,
        ctx: kxed_core::plugin::PluginDrain,
    ) -> kxed_core::plugin::PluginFuture<'a> {
        Box::pin(async move {
            if let Some(service) = &self.service {
                let drain = service.drain_for(ctx.remaining()).await;
                let shutdown = service.shutdown_for(ctx.remaining()).await;
                return match (drain, shutdown) {
                    (Ok(()), Ok(())) => Ok(()),
                    (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error.to_string().into()),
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
            if let Some(service) = self.service.take() {
                service
                    .shutdown_for(ctx.remaining())
                    .await
                    .map_err(|error| error.to_string())?;
            }
            Ok(())
        })
    }
}
