//! 依赖图校验与拓扑排序：重复 capability、缺依赖、缺 capability、弱序 capability 与依赖环判定。

use super::RegisteredPlugin;
use crate::plugin::{PluginCapabilityId, PluginError, PluginId, PluginResult};
use std::borrow::Borrow;
use std::collections::{BTreeSet, HashMap};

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
                .chain(&plugin.ordered_after_capabilities)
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
                let first = plugins[first];
                let composite = if first.embedded.contains(&plugin.id) {
                    Some(first.id.name())
                } else {
                    plugin
                        .embedded
                        .contains(&first.id)
                        .then_some(plugin.id.name())
                };
                return Err(PluginError::DuplicateCapability {
                    capability: capability.name(),
                    first: first.id.name(),
                    second: plugin.id.name(),
                    composite,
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
                    hint: capability.hint(),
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
