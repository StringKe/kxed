use super::context::{PluginBuild, PluginDrain, PluginReady, PluginShutdown, PluginStart};
use super::error::PluginError;
use super::{PluginCapability, PluginCapabilityId};
use std::any::{type_name, TypeId};
use std::fmt::{Debug, Formatter};
use std::future::Future;
use std::pin::Pin;

pub type PluginResult<T = ()> = std::result::Result<T, PluginError>;
pub type PluginFuture<'a> = Pin<Box<dyn Future<Output = PluginResult> + Send + 'a>>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PluginId {
    type_id: TypeId,
    name: &'static str,
}

impl PluginId {
    pub fn of<P: 'static>() -> Self {
        Self {
            type_id: TypeId::of::<P>(),
            name: type_name::<P>(),
        }
    }

    pub fn name(self) -> &'static str {
        self.name
    }
}

impl Debug for PluginId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.debug_tuple("PluginId").field(&self.name).finish()
    }
}

#[derive(Default)]
pub struct PluginDependencies {
    required: Vec<PluginId>,
    ordered_after: Vec<PluginId>,
    required_capabilities: Vec<PluginCapabilityId>,
    provided_capabilities: Vec<PluginCapabilityId>,
}

impl PluginDependencies {
    pub fn require<P: Plugin>(&mut self) -> &mut Self {
        let dependency = PluginId::of::<P>();
        if !self.required.contains(&dependency) {
            self.required.push(dependency);
        }
        self
    }

    pub fn after<P: Plugin>(&mut self) -> &mut Self {
        self.after_id(PluginId::of::<P>())
    }

    pub fn require_capability<C: PluginCapability>(&mut self) -> &mut Self {
        let capability = PluginCapabilityId::of::<C>();
        if !self.required_capabilities.contains(&capability) {
            self.required_capabilities.push(capability);
        }
        self
    }

    pub fn provide_capability<C: PluginCapability>(&mut self) -> &mut Self {
        let capability = PluginCapabilityId::of::<C>();
        if !self.provided_capabilities.contains(&capability) {
            self.provided_capabilities.push(capability);
        }
        self
    }

    #[doc(hidden)]
    pub fn after_id(&mut self, dependency: PluginId) -> &mut Self {
        if !self.ordered_after.contains(&dependency) {
            self.ordered_after.push(dependency);
        }
        self
    }

    pub(crate) fn into_parts(
        self,
    ) -> (
        Vec<PluginId>,
        Vec<PluginId>,
        Vec<PluginCapabilityId>,
        Vec<PluginCapabilityId>,
    ) {
        (
            self.required,
            self.ordered_after,
            self.required_capabilities,
            self.provided_capabilities,
        )
    }
}

pub trait Plugin: Send + 'static {
    fn dependencies(&self, _dependencies: &mut PluginDependencies) {}

    /// 自带绝对 deadline 的 cleanup hook 声明为 completion barrier：manager 不再用外层超时
    /// 丢弃它的 future，否则 owned task 的 abort 与 join 会在半途被打断而无人补做。
    fn cleanup_barrier(&self) -> super::CleanupBarrier {
        super::CleanupBarrier::None
    }

    fn build(&mut self, _ctx: &mut PluginBuild) -> PluginResult {
        Ok(())
    }

    fn start<'a>(&'a mut self, _ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn ready<'a>(&'a mut self, _ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    /// drain 的第一步：整个进程的全部 plugin 先按逆拓扑顺序各跑一遍 `begin_drain`，全部返回之后才开始跑第一个 `drain`。
    /// transport 在这里停止接纳新连接与新请求，已建立的连接保持可写到它自己的 `drain`；
    /// 需要给对端发最后一帧的 plugin 在自己的 `begin_drain` 里发，`drain` 时连接已经关闭。
    fn begin_drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async { Ok(()) })
    }
}
