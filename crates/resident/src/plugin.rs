//! `ResidentPlugin`：composition root 里挂载 Resident 能力的入口。没有任何
//! `#[resident]` 声明时立即空转，不 provide service、不 spawn task——这条决
//! 定 `default-process-smoke` 的固定端口占用假设不受影响。

use crate::declaration::{validate_residents, ResidentDecl};
use crate::service::{clear_active, install_active};
use crate::{ResidentService, ResidentSettings};
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginCapability, PluginDependencies, PluginDrain, PluginError,
    PluginFuture, PluginReady, PluginResult, PluginShutdown, PluginStart,
};
use std::sync::Arc;

/// 其他 Plugin 用 `dependencies.require_capability::<ResidentCapability>()`
/// 表达「需要 Resident 能力已经就绪」，不需要知道具体是哪个 Plugin 提供它。
#[derive(Clone, Copy, Debug, Default)]
pub struct ResidentCapability;

impl PluginCapability for ResidentCapability {}

pub struct ResidentPlugin {
    settings: ResidentSettings,
    service: Option<Arc<ResidentService>>,
}

impl ResidentPlugin {
    pub fn new(settings: ResidentSettings) -> Self {
        Self {
            settings,
            service: None,
        }
    }

    fn close(&mut self) {
        if let Some(service) = self.service.take() {
            service.shutdown();
            clear_active(&service);
        }
    }

    fn has_declarations() -> bool {
        inventory::iter::<ResidentDecl>.into_iter().next().is_some()
    }
}

impl Default for ResidentPlugin {
    fn default() -> Self {
        Self::new(ResidentSettings::default())
    }
}

impl Plugin for ResidentPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<ResidentCapability>();
    }

    fn build(&mut self, _ctx: &mut PluginBuild) -> PluginResult {
        self.settings
            .validate()
            .map_err(|error| PluginError::message(error.to_string()))?;
        validate_residents().map_err(|error| PluginError::message(error.to_string()))
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            if !Self::has_declarations() {
                return Ok(());
            }
            let service =
                ctx.provide(ResidentService::new(self.settings.clone(), ctx.app_state()))?;
            self.service = Some(service.clone());
            install_active(&service).map_err(PluginError::message)
        })
    }

    fn ready<'a>(&'a mut self, _ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            if let Some(service) = &self.service {
                service.drain();
            }
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            self.close();
            Ok(())
        })
    }
}

impl Drop for ResidentPlugin {
    fn drop(&mut self) {
        self.close();
    }
}
