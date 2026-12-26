use super::{PluginRegistry, RegisteredPlugin, resolve_graph, resolve_partial_graph};
use crate::command::RouteInfo;
use crate::plugin::probe::Published;
use crate::plugin::{PluginCapabilityId, PluginError, PluginId, PluginResult, ProcessLocalProbe};
use crate::{ConfigRepository, ProcessLocalUse, ProcessTopology};
use std::sync::Arc;

impl RegisteredPlugin {
    /// `config check` 对一个条目下的两类结论：[`Plugin::check_config`](crate::plugin::Plugin::check_config) 与进程内实现面在集群下是否被承认。
    /// 启动在 `build` 之前重跑它，同一份配置在预检与启动里因此得到同一结论。
    pub(crate) fn preflight(
        &self,
        probe: &ProcessLocalProbe,
        topology: Option<&ProcessTopology>,
    ) -> PluginResult {
        self.plugin.check_config(probe)?;
        let uses = self.plugin.process_local_surfaces(probe)?;
        topology.map_or(Ok(()), |topology| topology.check_process_local(&uses))
    }
}

/// 注册顺序上各条目在 `declare` 里发布的值，预检与 start 的 probe 共用这一份。
pub(crate) fn published_of(entries: &[RegisteredPlugin]) -> Published {
    Published(
        entries
            .iter()
            .flat_map(|entry| entry.published.iter().cloned())
            .collect(),
    )
}

/// 已注册条目声明提供的全部能力标识（去重保序），预检与 start 的 probe 共用这一份。
pub(crate) fn capabilities_of(entries: &[RegisteredPlugin]) -> Arc<[PluginCapabilityId]> {
    let mut capabilities = Vec::new();
    for entry in entries {
        for capability in &entry.provided_capabilities {
            if !capabilities.contains(capability) {
                capabilities.push(*capability);
            }
        }
    }
    capabilities.into()
}

/// 拦截直接重复注册以及经 `embedded_plugins()` 引入的重复注册冲突。
pub(super) fn check_entry_conflict(
    existing: &[&RegisteredPlugin],
    incoming: &RegisteredPlugin,
) -> PluginResult {
    for current in existing {
        if current.id == incoming.id {
            return Err(PluginError::DuplicatePlugin {
                plugin: incoming.id.name(),
            });
        }
        if current.embedded.contains(&incoming.id) {
            return Err(PluginError::EmbeddedPluginConflict {
                plugin: incoming.id.name(),
                first: current.id.name(),
                second: incoming.id.name(),
            });
        }
        if incoming.embedded.contains(&current.id) {
            return Err(PluginError::EmbeddedPluginConflict {
                plugin: current.id.name(),
                first: current.id.name(),
                second: incoming.id.name(),
            });
        }
        if let Some(shared) = incoming
            .embedded
            .iter()
            .find(|embedded| current.embedded.contains(embedded))
        {
            return Err(PluginError::EmbeddedPluginConflict {
                plugin: shared.name(),
                first: current.id.name(),
                second: incoming.id.name(),
            });
        }
    }
    Ok(())
}

impl PluginRegistry {
    /// 已注册条目在 `declare` 里发布的值，预检的 probe 经 [`ProcessLocalProbe::with_published`] 装入它。
    pub fn published(&self) -> Published {
        published_of(&self.entries)
    }

    /// 合并框架内置与当前 registry 在 `declare` 里发布的值（按框架在前、业务在后的注册顺序），供预检 probe 与 `start` 对齐。
    pub fn published_with(&self, framework: &PluginRegistry) -> Published {
        Published(
            framework
                .entries
                .iter()
                .chain(&self.entries)
                .flat_map(|entry| entry.published.iter().cloned())
                .collect(),
        )
    }

    /// 已注册条目声明提供的能力集合，预检的 probe 经 [`ProcessLocalProbe::with_capabilities`] 装入它。
    pub fn provided_capabilities(&self) -> Vec<PluginCapabilityId> {
        capabilities_of(&self.entries).to_vec()
    }

    /// 合并框架内置与当前 registry 声明提供的能力集合（去重保序），供预检 probe 与 `start` 对齐。
    pub fn provided_capabilities_with(
        &self,
        framework: &PluginRegistry,
    ) -> Vec<PluginCapabilityId> {
        let mut capabilities = Vec::new();
        for entry in framework.entries.iter().chain(&self.entries) {
            for capability in &entry.provided_capabilities {
                if !capabilities.contains(capability) {
                    capabilities.push(*capability);
                }
            }
        }
        capabilities
    }

    /// 已注册的 plugin 加上它们的 [`Plugin::embedded_plugins`](crate::plugin::Plugin::embedded_plugins)，用于判定配置 section 有没有读者。
    #[doc(hidden)]
    pub fn config_reader_ids(&self) -> Vec<PluginId> {
        self.entries
            .iter()
            .flat_map(|entry| std::iter::once(entry.id).chain(entry.embedded.iter().copied()))
            .collect()
    }

    /// 预检不启动 plugin，逐个取各条目的 [`Plugin::process_local_surfaces`](crate::plugin::Plugin::process_local_surfaces)。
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

    /// 预检不启动 plugin，逐个取各条目的 [`Plugin::check_config`](crate::plugin::Plugin::check_config)。
    #[doc(hidden)]
    pub fn check_config(&self, probe: &ProcessLocalProbe) -> Vec<PluginResult> {
        self.entries
            .iter()
            .map(|entry| entry.plugin.check_config(probe))
            .collect()
    }

    /// 离线的 `routes` 命令不启动 plugin，逐个取各条目的 [`Plugin::routes`](crate::plugin::Plugin::routes) 与条目类型。
    #[doc(hidden)]
    pub fn routes(
        &self,
        config: &ConfigRepository,
    ) -> Vec<(PluginId, PluginResult<Vec<RouteInfo>>)> {
        self.entries
            .iter()
            .map(|entry| (entry.id, entry.plugin.routes(config)))
            .collect()
    }

    /// 预检不启动 plugin：`framework` 是 assembly 先于本 registry 注册的条目，注册错误、与 framework 重名和依赖图按 `PluginManager::build` 的同一组判定报出。`partial` 表示 App 还有没有实例的 plugin，缺依赖与缺 capability 不下结论。
    #[doc(hidden)]
    pub fn graph_errors(&self, framework: &PluginRegistry, partial: bool) -> Vec<String> {
        let mut errors: Vec<String> = framework
            .errors
            .iter()
            .chain(&self.errors)
            .map(ToString::to_string)
            .collect();
        let mut entries: Vec<&RegisteredPlugin> = framework.entries.iter().collect();
        for entry in &self.entries {
            if let Err(conflict) = check_entry_conflict(&entries, entry) {
                errors.push(conflict.to_string());
            } else {
                entries.push(entry);
            }
        }
        let resolved = if partial {
            resolve_partial_graph(&entries)
        } else {
            resolve_graph(&entries)
        };
        errors.extend(resolved.err().map(|error| error.to_string()));
        errors
    }
}
