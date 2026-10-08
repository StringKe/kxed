use super::{resolve_graph, resolve_partial_graph, PluginRegistry, RegisteredPlugin};
use crate::plugin::PluginError;

impl PluginRegistry {
    /// 预检不启动 plugin：`framework` 是 assembly 先于本 registry 注册的条目，注册错误、与 framework 重名和依赖图
    /// 按 `PluginManager::build` 的同一组判定报出。`partial` 表示 App 还有没有实例的 plugin，缺依赖与缺 capability 不下结论。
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
            if entries.iter().any(|current| current.id == entry.id) {
                let duplicate = PluginError::DuplicatePlugin {
                    plugin: entry.id.name(),
                };
                errors.push(duplicate.to_string());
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
