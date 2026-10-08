mod erased;
mod preflight;

use super::trace::catch_sync;
use super::{
    Plugin, PluginCapabilityId, PluginDeclaration, PluginError, PluginId, PluginPhase,
    PluginResult, ProcessLocalProbe,
};
use crate::ProcessLocalUse;
use erased::ErasedPlugin;
use std::borrow::Borrow;
use std::collections::{BTreeSet, HashMap};

pub(crate) struct RegisteredPlugin {
    pub(crate) id: PluginId,
    pub(crate) required: Vec<PluginId>,
    pub(crate) ordered_after: Vec<PluginId>,
    pub(crate) required_capabilities: Vec<PluginCapabilityId>,
    pub(crate) provided_capabilities: Vec<PluginCapabilityId>,
    pub(crate) cleanup: CleanupBarrier,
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
            provided_capabilities: parts.provided_capabilities,
            cleanup: cleanup.unwrap_or(parts.cleanup),
            plugin: Box::new(plugin),
        })
    }
}

/// 声明哪个 cleanup hook 是 completion barrier：manager 对它不套外层超时，hook 必须自己用
/// `ctx.remaining()` 有界。用于持有业务 future 的 plugin，否则超时丢弃 future 会让 abort 与 join 半途中断。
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
        if self.entries.iter().any(|current| current.id == entry.id) {
            return Err(PluginError::DuplicatePlugin {
                plugin: entry.id.name(),
            });
        }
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
            if self.entries.iter().any(|current| current.id == entry.id) {
                self.errors.push(PluginError::DuplicatePlugin {
                    plugin: entry.id.name(),
                });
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

    /// 预检不启动 plugin，逐个取各条目的 [`Plugin::process_local_surfaces`]。
    #[doc(hidden)]
    pub fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> Vec<PluginResult<Vec<ProcessLocalUse>>> {
        self.entries
            .iter()
            .map(|entry| entry.plugin.process_local_surfaces(probe))
            .collect()
    }

    /// 预检不启动 plugin，逐个取各条目的 [`Plugin::check_config`]。
    #[doc(hidden)]
    pub fn check_config(&self, probe: &ProcessLocalProbe) -> Vec<PluginResult> {
        self.entries
            .iter()
            .map(|entry| entry.plugin.check_config(probe))
            .collect()
    }

    /// 给整批条目补软顺序边：`ordered_after` 只要求被引用的 plugin 已注册，
    /// 缺席时不成边，因此对空 registry 与未注册的 id 都是无操作。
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

/// `PluginManager::build` 与预检共用的判定：重复 capability、缺依赖、缺 capability 与环，返回启动顺序。
pub(crate) fn resolve_graph<P: Borrow<RegisteredPlugin>>(
    plugins: &[P],
) -> PluginResult<Vec<usize>> {
    let plugins: Vec<&RegisteredPlugin> = plugins.iter().map(Borrow::borrow).collect();
    let index = plugin_index(&plugins);
    let capabilities = capability_providers(&plugins)?;
    validate_dependencies(&plugins, &index)?;
    validate_capabilities(&plugins, &capabilities)?;
    topological_order(&plugins, &index, &capabilities)
}

/// 还有没有实例的 plugin 时，它们的 id 与 capability 不可见，只判重复 capability 与环。
pub(crate) fn resolve_partial_graph(plugins: &[&RegisteredPlugin]) -> PluginResult<Vec<usize>> {
    let index = plugin_index(plugins);
    let capabilities = capability_providers(plugins)?;
    topological_order(plugins, &index, &capabilities)
}

fn plugin_index(plugins: &[&RegisteredPlugin]) -> HashMap<PluginId, usize> {
    plugins
        .iter()
        .enumerate()
        .map(|(position, plugin)| (plugin.id, position))
        .collect()
}

fn topological_order(
    plugins: &[&RegisteredPlugin],
    index: &HashMap<PluginId, usize>,
    capabilities: &HashMap<PluginCapabilityId, usize>,
) -> PluginResult<Vec<usize>> {
    let dependencies = graph_dependencies(plugins, index, capabilities);
    let mut indegree = dependencies.iter().map(Vec::len).collect::<Vec<_>>();
    let mut dependents = vec![Vec::new(); plugins.len()];
    for (position, dependencies) in dependencies.iter().enumerate() {
        for dependency in dependencies {
            dependents[*dependency].push(position);
        }
    }
    let mut ready = indegree
        .iter()
        .enumerate()
        .filter_map(|(position, degree)| (*degree == 0).then_some(position))
        .collect::<BTreeSet<_>>();
    let mut order = Vec::with_capacity(plugins.len());
    while let Some(position) = ready.pop_first() {
        order.push(position);
        for dependent in &dependents[position] {
            indegree[*dependent] -= 1;
            if indegree[*dependent] == 0 {
                ready.insert(*dependent);
            }
        }
    }
    if order.len() != plugins.len() {
        return Err(PluginError::DependencyCycle {
            plugins: find_cycle(plugins, &dependencies),
        });
    }
    Ok(order)
}

fn graph_dependencies(
    plugins: &[&RegisteredPlugin],
    index: &HashMap<PluginId, usize>,
    capabilities: &HashMap<PluginCapabilityId, usize>,
) -> Vec<Vec<usize>> {
    plugins
        .iter()
        .map(|plugin| {
            let plugin_dependencies = plugin
                .required
                .iter()
                .chain(&plugin.ordered_after)
                .filter_map(|dependency| index.get(dependency).copied());
            let capability_dependencies = plugin
                .required_capabilities
                .iter()
                .filter_map(|capability| capabilities.get(capability).copied());
            plugin_dependencies
                .chain(capability_dependencies)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        })
        .collect()
}

fn capability_providers(
    plugins: &[&RegisteredPlugin],
) -> PluginResult<HashMap<PluginCapabilityId, usize>> {
    let mut providers = HashMap::new();
    for (position, plugin) in plugins.iter().enumerate() {
        for capability in &plugin.provided_capabilities {
            if let Some(first) = providers.insert(*capability, position) {
                return Err(PluginError::DuplicateCapability {
                    capability: capability.name(),
                    first: plugins[first].id.name(),
                    second: plugin.id.name(),
                });
            }
        }
    }
    Ok(providers)
}

fn validate_capabilities(
    plugins: &[&RegisteredPlugin],
    providers: &HashMap<PluginCapabilityId, usize>,
) -> PluginResult {
    for plugin in plugins {
        for capability in &plugin.required_capabilities {
            if !providers.contains_key(capability) {
                return Err(PluginError::MissingCapability {
                    plugin: plugin.id.name(),
                    capability: capability.name(),
                });
            }
        }
    }
    Ok(())
}

fn validate_dependencies(
    plugins: &[&RegisteredPlugin],
    index: &HashMap<PluginId, usize>,
) -> PluginResult {
    for plugin in plugins {
        for dependency in &plugin.required {
            if !index.contains_key(dependency) {
                return Err(PluginError::MissingDependency {
                    plugin: plugin.id.name(),
                    dependency: dependency.name(),
                });
            }
        }
    }
    Ok(())
}

fn find_cycle(plugins: &[&RegisteredPlugin], dependencies: &[Vec<usize>]) -> Vec<&'static str> {
    let mut marks = vec![0_u8; plugins.len()];
    let mut stack = Vec::new();
    for position in 0..plugins.len() {
        if let Some(cycle) = visit(position, plugins, dependencies, &mut marks, &mut stack) {
            return cycle;
        }
    }
    plugins.iter().map(|plugin| plugin.id.name()).collect()
}

fn visit(
    position: usize,
    plugins: &[&RegisteredPlugin],
    dependencies: &[Vec<usize>],
    marks: &mut [u8],
    stack: &mut Vec<usize>,
) -> Option<Vec<&'static str>> {
    if marks[position] == 2 {
        return None;
    }
    if marks[position] == 1 {
        let start = stack.iter().position(|item| *item == position).unwrap_or(0);
        let mut cycle = stack[start..]
            .iter()
            .map(|item| plugins[*item].id.name())
            .collect::<Vec<_>>();
        cycle.push(plugins[position].id.name());
        return Some(cycle);
    }
    marks[position] = 1;
    stack.push(position);
    for dependency in &dependencies[position] {
        if let Some(cycle) = visit(*dependency, plugins, dependencies, marks, stack) {
            return Some(cycle);
        }
    }
    stack.pop();
    marks[position] = 2;
    None
}

#[cfg(test)]
mod tests;
