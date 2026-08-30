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

    fn build(&mut self, _ctx: &mut PluginBuild) -> PluginResult {
        Ok(())
    }

    fn start<'a>(&'a mut self, _ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn ready<'a>(&'a mut self, _ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async { Ok(()) })
    }
}
