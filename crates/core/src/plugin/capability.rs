use std::any::{type_name, TypeId};
use std::fmt::{Debug, Formatter};

pub trait PluginCapability: Send + Sync + 'static {}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PluginCapabilityId {
    type_id: TypeId,
    name: &'static str,
}

impl PluginCapabilityId {
    pub fn of<C: PluginCapability>() -> Self {
        Self {
            type_id: TypeId::of::<C>(),
            name: type_name::<C>(),
        }
    }

    pub fn name(self) -> &'static str {
        self.name
    }
}

impl Debug for PluginCapabilityId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("PluginCapabilityId")
            .field(&self.name)
            .finish()
    }
}
