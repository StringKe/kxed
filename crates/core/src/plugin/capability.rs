use std::any::{type_name, TypeId};
use std::fmt::{Debug, Formatter};

/// 缺失该能力时的修复线索，由能力提供方按类型静态声明。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CapabilityHint {
    pub plugin: &'static str,
    pub feature: &'static str,
}

impl CapabilityHint {
    pub const fn new(plugin: &'static str, feature: &'static str) -> Self {
        Self { plugin, feature }
    }
}

pub trait PluginCapability: Send + Sync + 'static {
    const HINT: Option<CapabilityHint> = None;
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PluginCapabilityId {
    type_id: TypeId,
    name: &'static str,
    hint: Option<CapabilityHint>,
}

impl PluginCapabilityId {
    pub fn of<C: PluginCapability>() -> Self {
        Self {
            type_id: TypeId::of::<C>(),
            name: type_name::<C>(),
            hint: C::HINT,
        }
    }

    pub fn name(self) -> &'static str {
        self.name
    }

    pub fn hint(self) -> Option<CapabilityHint> {
        self.hint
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
