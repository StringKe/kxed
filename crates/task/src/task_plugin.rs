use crate::{TaskRouteAdapter, TaskService, TaskSettings};
use std::sync::Arc;

pub struct TaskPlugin {
    settings: TaskSettings,
    adapter: Arc<dyn TaskRouteAdapter>,
    service: Option<TaskService>,
    drained: bool,
}

impl TaskPlugin {
    pub fn new(settings: TaskSettings) -> Self {
        Self {
            settings,
            adapter: crate::InstalledTaskAdapter::local().inner(),
            service: None,
            drained: false,
        }
    }

    pub fn with_adapter(mut self, adapter: Arc<dyn TaskRouteAdapter>) -> Self {
        self.adapter = adapter;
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

    fn start<'a>(
        &'a mut self,
        ctx: kxed_core::plugin::PluginStart,
    ) -> kxed_core::plugin::PluginFuture<'a> {
        Box::pin(async move {
            let service = TaskService::with_adapter(self.settings.clone(), self.adapter.clone())
                .map_err(|error| error.to_string())?;
            if let Err(error) = ctx.provide(service.clone()) {
                let cleanup = service.shutdown().await;
                return match cleanup {
                    Ok(()) => Err(error),
                    Err(cleanup) => Err(format!("{error}; Task cleanup failed: {cleanup}").into()),
                };
            }
            self.drained = false;
            self.service = Some(service);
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
