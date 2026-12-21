mod erased;
mod preflight;
mod resolve;
pub(crate) use preflight::{capabilities_of, published_of};
pub(crate) use resolve::{resolve_graph, resolve_partial_graph};

use super::trace::catch_sync;
use super::{
    Plugin, PluginBundle, PluginCapabilityId, PluginDeclaration, PluginError, PluginId,
    PluginPhase, PluginResult,
};
use erased::ErasedPlugin;
use preflight::check_entry_conflict;
use std::any::Any;
use std::sync::Arc;

pub(crate) struct RegisteredPlugin {
    pub(crate) id: PluginId,
    pub(crate) required: Vec<PluginId>,
    pub(crate) ordered_after: Vec<PluginId>,
    pub(crate) required_capabilities: Vec<PluginCapabilityId>,
    pub(crate) ordered_after_capabilities: Vec<PluginCapabilityId>,
    pub(crate) provided_capabilities: Vec<PluginCapabilityId>,
    pub(crate) cleanup: CleanupBarrier,
    pub(crate) embedded: Vec<PluginId>,
    pub(crate) published: Vec<Arc<dyn Any + Send + Sync>>,
    pub(crate) plugin: Box<dyn ErasedPlugin>,
}

impl RegisteredPlugin {
    fn new<P: Plugin>(plugin: P, cleanup: Option<CleanupBarrier>) -> PluginResult<Self> {
        let id = PluginId::of::<P>();
        let mut declaration = PluginDeclaration::default();
        catch_sync(|| {
            plugin.declare(&mut declaration);
            Ok(())
        })
        .map_err(|source| PluginError::lifecycle(id.name(), PluginPhase::Register, source))?;
        let parts = declaration.into_parts();
        Ok(Self {
            id,
            required: parts.required,
            ordered_after: parts.ordered_after,
            required_capabilities: parts.required_capabilities,
            ordered_after_capabilities: parts.ordered_after_capabilities,
            provided_capabilities: parts.provided_capabilities,
            cleanup: cleanup.unwrap_or(parts.cleanup),
            embedded: P::embedded_plugins(),
            published: parts.published,
            plugin: Box::new(plugin),
        })
    }
}

/// 声明哪个 cleanup hook 是 completion barrier：manager 对它不套外层超时，hook 必须自己用 `ctx.remaining()` 有界。用于持有业务 future 的 plugin，否则超时丢弃 future 会让 abort 与 join 半途中断。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CleanupBarrier {
    #[default]
    None,
    Drain,
    Shutdown,
}

#[derive(Default)]
/// 收集一组尚未启动的 Plugin，供 composition root 一次性交给 `PluginManager`。
/// duplicate 与 dependency 错误会在注册或 build 阶段明确返回。
pub struct PluginRegistry {
    entries: Vec<RegisteredPlugin>,
    errors: Vec<PluginError>,
}

impl PluginRegistry {
    /// 创建空 registry。
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册 Plugin，并把同步 registration error 保留到 manager build 阶段返回。
    pub fn register<P: Plugin>(&mut self, plugin: P) -> &mut Self {
        if let Err(error) = self.try_register(plugin) {
            self.errors.push(error);
        }
        self
    }

    /// 注册 Plugin，并立即返回同步 registration error。
    pub fn try_register<P: Plugin>(&mut self, plugin: P) -> PluginResult<&mut Self> {
        self.push(RegisteredPlugin::new(plugin, None)?)
    }

    /// 展开注册一个 [`PluginBundle`]，同步注册错误保留到 manager build 阶段统一返回。
    pub fn register_bundle<B: PluginBundle>(&mut self, bundle: B) -> &mut Self {
        let mut staged = Self::new();
        if let Err(error) = bundle.register(&mut staged) {
            self.errors.push(error);
        }
        self.extend(staged)
    }

    /// 展开注册一个 [`PluginBundle`]，并立即返回同步 registration error（失败时不污染已有条目）。
    pub fn try_register_bundle<B: PluginBundle>(&mut self, bundle: B) -> PluginResult<&mut Self> {
        let mut staged = Self::new();
        bundle.register(&mut staged)?;
        let (entries, mut errors) = staged.into_parts();
        if !errors.is_empty() {
            return Err(if errors.len() == 1 {
                errors.remove(0)
            } else {
                PluginError::Registration { errors }
            });
        }
        let mut preview: Vec<&RegisteredPlugin> = self.entries.iter().collect();
        for entry in &entries {
            check_entry_conflict(&preview, entry)?;
            preview.push(entry);
        }
        self.entries.extend(entries);
        Ok(self)
    }

    /// 覆盖 plugin 自己在 `declare` 里声明的 completion barrier。
    #[doc(hidden)]
    pub fn try_register_with_cleanup<P: Plugin>(
        &mut self,
        plugin: P,
        cleanup: CleanupBarrier,
    ) -> PluginResult<&mut Self> {
        self.push(RegisteredPlugin::new(plugin, Some(cleanup))?)
    }

    fn push(&mut self, entry: RegisteredPlugin) -> PluginResult<&mut Self> {
        let existing: Vec<&RegisteredPlugin> = self.entries.iter().collect();
        check_entry_conflict(&existing, &entry)?;
        self.entries.push(entry);
        Ok(self)
    }

    pub(crate) fn into_parts(self) -> (Vec<RegisteredPlugin>, Vec<PluginError>) {
        (self.entries, self.errors)
    }

    /// 合并另一个 registry，并保留其中已经捕获的 registration error。
    pub fn extend(&mut self, other: Self) -> &mut Self {
        self.errors.extend(other.errors);
        for entry in other.entries {
            let existing: Vec<&RegisteredPlugin> = self.entries.iter().collect();
            if let Err(error) = check_entry_conflict(&existing, &entry) {
                self.errors.push(error);
            } else {
                self.entries.push(entry);
            }
        }
        self
    }

    #[doc(hidden)]
    pub fn ids(&self) -> Vec<PluginId> {
        self.entries.iter().map(|entry| entry.id).collect()
    }

    /// 给整批条目补软顺序边：`ordered_after` 只要求被引用的 plugin 已注册，缺席时不成边，因此对空 registry 与未注册的 id 都是无操作。
    pub(crate) fn add_ordered_after(&mut self, after: &[PluginId]) {
        for entry in &mut self.entries {
            for id in after {
                if *id != entry.id && !entry.ordered_after.contains(id) {
                    entry.ordered_after.push(*id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
