//! `Plugin` 的 hook 返回 `impl Future`，不能做成 trait object；plugin 图存放的是这个对象安全的擦除层。

use crate::command::RouteInfo;
use crate::plugin::api::HookFuture;
use crate::plugin::{Plugin, PluginBuild, PluginResult, PluginRun, PluginStop, ProcessLocalProbe};
use crate::{ConfigRepository, ProcessLocalUse};

pub(crate) trait ErasedPlugin: Send {
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult;

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>>;

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult;

    fn routes(&self, config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>>;

    fn start(&mut self, ctx: PluginRun) -> HookFuture<'_>;

    fn ready(&mut self, ctx: PluginRun) -> HookFuture<'_>;

    fn begin_drain(&mut self, ctx: PluginStop) -> HookFuture<'_>;

    fn drain(&mut self, ctx: PluginStop) -> HookFuture<'_>;

    fn shutdown(&mut self, ctx: PluginStop) -> HookFuture<'_>;
}

impl<P: Plugin> ErasedPlugin for P {
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        Plugin::build(self, ctx)
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        Plugin::process_local_surfaces(self, probe)
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Plugin::check_config(self, probe)
    }

    fn routes(&self, config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        Plugin::routes(self, config)
    }

    fn start(&mut self, ctx: PluginRun) -> HookFuture<'_> {
        Box::pin(Plugin::start(self, ctx))
    }

    fn ready(&mut self, ctx: PluginRun) -> HookFuture<'_> {
        Box::pin(Plugin::ready(self, ctx))
    }

    fn begin_drain(&mut self, ctx: PluginStop) -> HookFuture<'_> {
        Box::pin(Plugin::begin_drain(self, ctx))
    }

    fn drain(&mut self, ctx: PluginStop) -> HookFuture<'_> {
        Box::pin(Plugin::drain(self, ctx))
    }

    fn shutdown(&mut self, ctx: PluginStop) -> HookFuture<'_> {
        Box::pin(Plugin::shutdown(self, ctx))
    }
}
