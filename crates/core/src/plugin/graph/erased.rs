//! `Plugin` 的 hook 返回 `impl Future`，不能做成 trait object；plugin 图存放的是这个对象安全的擦除层。

use crate::plugin::api::HookFuture;
use crate::plugin::{
    Plugin, PluginBuild, PluginDrain, PluginReady, PluginResult, PluginShutdown, PluginStart,
};

pub(crate) trait ErasedPlugin: Send {
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult;

    fn start(&mut self, ctx: PluginStart) -> HookFuture<'_>;

    fn ready(&mut self, ctx: PluginReady) -> HookFuture<'_>;

    fn begin_drain(&mut self, ctx: PluginDrain) -> HookFuture<'_>;

    fn drain(&mut self, ctx: PluginDrain) -> HookFuture<'_>;

    fn shutdown(&mut self, ctx: PluginShutdown) -> HookFuture<'_>;
}

impl<P: Plugin> ErasedPlugin for P {
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        Plugin::build(self, ctx)
    }

    fn start(&mut self, ctx: PluginStart) -> HookFuture<'_> {
        Box::pin(Plugin::start(self, ctx))
    }

    fn ready(&mut self, ctx: PluginReady) -> HookFuture<'_> {
        Box::pin(Plugin::ready(self, ctx))
    }

    fn begin_drain(&mut self, ctx: PluginDrain) -> HookFuture<'_> {
        Box::pin(Plugin::begin_drain(self, ctx))
    }

    fn drain(&mut self, ctx: PluginDrain) -> HookFuture<'_> {
        Box::pin(Plugin::drain(self, ctx))
    }

    fn shutdown(&mut self, ctx: PluginShutdown) -> HookFuture<'_> {
        Box::pin(Plugin::shutdown(self, ctx))
    }
}
