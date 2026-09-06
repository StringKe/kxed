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
    drained: bool,
}

impl TaskPlugin {
    pub fn new(settings: TaskSettings) -> Self {
        Self {
            settings,
            adapter: crate::InstalledTaskAdapter::local().inner(),
            cron_placement: Arc::new(LocalCronPlacement),
            control: Arc::new(LocalTaskControlAdapter),
            service: None,
            drained: false,
        }
    }

    pub fn with_adapter(mut self, adapter: Arc<dyn TaskRouteAdapter>) -> Self {
        self.adapter = adapter;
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
        crate::validate_registry().map_err(|error| error.to_string())?;
        Ok(())
    }

    /// `shutdown` 自己用 `ctx.remaining()` 有界，但它必须跑完：外层超时丢弃
    /// future 会让 scheduler 与入站远端执行停在 join 中途，随后 `AppState`
    /// 清空，业务依赖比 handler future 先被释放。
    fn cleanup_barrier(&self) -> kxed_core::plugin::CleanupBarrier {
        kxed_core::plugin::CleanupBarrier::Shutdown
    }

    fn start<'a>(
        &'a mut self,
        ctx: kxed_core::plugin::PluginStart,
    ) -> kxed_core::plugin::PluginFuture<'a> {
        Box::pin(async move {
            let service = TaskService::with_adapters(
                self.settings.clone(),
                self.adapter.clone(),
                self.cron_placement.clone(),
                self.control.clone(),
            )
            .map_err(|error| error.to_string())?;
            service.bind_activation(ctx.activation());
            if let Err(error) = ctx.provide(service.clone()) {
                let cleanup = service.shutdown().await;
                return match cleanup {
                    Ok(()) => Err(error),
                    Err(cleanup) => Err(format!("{error}; Task cleanup failed: {cleanup}").into()),
                };
            }
            self.drained = false;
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
                service
                    .drain_for(ctx.remaining())
                    .await
                    .map_err(|error| error.to_string())?;
            }
            self.drained = true;
            Ok(())
        })
    }

    fn shutdown<'a>(
        &'a mut self,
        ctx: kxed_core::plugin::PluginShutdown,
    ) -> kxed_core::plugin::PluginFuture<'a> {
        Box::pin(async move {
            if let Some(service) = self.service.take() {
                if !self.drained {
                    service.close_external();
                }
                service
                    .shutdown_for(ctx.remaining())
                    .await
                    .map_err(|error| error.to_string())?;
            }
            Ok(())
        })
    }
}
