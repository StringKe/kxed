use crate::config::MAX_PATH_RULES;
use crate::AuthConfig;
use kxed_core::is_path_rule;
use kxed_core::plugin::PluginResult;
use std::collections::BTreeSet;
use std::sync::Mutex;

/// 其他 plugin 自己挂载、必须匿名可达的路径前缀，与 `auth.anonymous_paths` 合并成同一张路径策略表。
/// AuthPlugin 在 build 期放进 AppState；依赖 [`AuthCapability`](crate::AuthCapability) 的 plugin 在自己的 `build` 里登记，
/// AuthPlugin 的 `start` 读取后封存，之后的登记失败，路由前缀因此只在挂载它的 plugin 里写一次。
#[derive(Default)]
pub struct AnonymousPaths {
    state: Mutex<Registry>,
}

#[derive(Default)]
struct Registry {
    prefixes: BTreeSet<String>,
    sealed: bool,
}

const UNAVAILABLE: &str = "anonymous path registry is unavailable";

impl AnonymousPaths {
    pub fn register(&self, prefix: &str) -> PluginResult {
        if !is_path_rule(prefix) {
            return Err(format!(
                "anonymous path {prefix:?} is not a path rule accepted by kxed_core::is_path_rule"
            )
            .into());
        }
        let mut registry = self.state.lock().map_err(|_| UNAVAILABLE)?;
        if registry.sealed {
            return Err(format!(
                "anonymous path {prefix} must be registered in Plugin::build, before AuthPlugin starts"
            )
            .into());
        }
        registry.prefixes.insert(prefix.to_owned());
        Ok(())
    }

    /// 封存后返回配置里还没有的前缀；与 `auth.required_paths` 同名的前缀在启动时拒绝，不静默改写显式配置。
    pub(crate) fn seal(&self, config: &AuthConfig) -> PluginResult<Vec<String>> {
        let mut registry = self.state.lock().map_err(|_| UNAVAILABLE)?;
        registry.sealed = true;
        let conflict = registry
            .prefixes
            .iter()
            .find(|prefix| config.required_paths.contains(prefix));
        if let Some(conflict) = conflict {
            return Err(format!(
                "path {conflict} is registered as anonymous by a plugin and also listed in auth.required_paths: remove it from auth.required_paths"
            )
            .into());
        }
        let added: Vec<String> = registry
            .prefixes
            .iter()
            .filter(|prefix| !config.anonymous_paths.contains(prefix))
            .cloned()
            .collect();
        let total = config.anonymous_paths.len() + config.required_paths.len() + added.len();
        if total > MAX_PATH_RULES {
            return Err(format!(
                "authentication path rules exceed {MAX_PATH_RULES} entries including plugin-registered anonymous paths"
            )
            .into());
        }
        Ok(added)
    }
}
