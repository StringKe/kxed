use crate::auth::config::MAX_PATH_RULES;
use crate::auth::plugin::LoginPage;
use crate::auth::AuthConfig;
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::{is_path_rule, GuardName};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

/// 供依赖 [`crate::auth::AuthCapability`] 的插件在 `Plugin::build` 阶段注册公开路由的匿名路径登记表，在 `AuthPlugin` 启动时与 `auth.anonymous_paths` 合并封存。
#[derive(Default)]
pub struct AnonymousPaths {
    state: Mutex<Registry>,
}

#[derive(Default)]
struct Registry {
    prefixes: BTreeSet<String>,
    exact: BTreeSet<String>,
    sealed: bool,
}

/// 单条匿名放行规则：`Prefix` 覆盖自身及段边界下的子路径，`Exact` 仅覆盖精确路径本身（不含子路径与尾斜杠）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnonymousRule<'a> {
    Prefix(&'a str),
    Exact(&'a str),
}

#[derive(Default)]
pub(crate) struct Registered {
    prefixes: Vec<String>,
    exact: Vec<String>,
    pub(crate) login_pages: BTreeMap<GuardName, LoginPage>,
}

impl Registered {
    pub(crate) fn rules(&self) -> Vec<AnonymousRule<'_>> {
        let prefixes = self.prefixes.iter().map(|path| AnonymousRule::Prefix(path));
        let exact = self.exact.iter().map(|path| AnonymousRule::Exact(path));
        prefixes.chain(exact).collect()
    }
}

const UNAVAILABLE: &str = "anonymous path registry is unavailable";

impl AnonymousPaths {
    /// 登记公开路径前缀，仅适用于整棵子树均公开可达的插件挂载点。
    pub fn register(&self, prefix: &str) -> PluginResult {
        self.insert(prefix, |registry| &mut registry.prefixes)
    }

    /// 登记单条精确匿名路径，挂在其下的子路由仍遵循 `auth.default_policy`；登录页请改为在 `Plugin::declare` 中发布 [`crate::auth::LoginPageRegistration`]。
    pub fn register_exact(&self, path: &str) -> PluginResult {
        self.insert(path, |registry| &mut registry.exact)
    }

    fn insert(
        &self,
        path: &str,
        set: impl FnOnce(&mut Registry) -> &mut BTreeSet<String>,
    ) -> PluginResult {
        if !is_path_rule(path) {
            return Err(format!(
                "anonymous path {path:?} is not a path rule accepted by kxed_core::is_path_rule"
            )
            .into());
        }
        let mut registry = self.state.lock().map_err(|_| UNAVAILABLE)?;
        if registry.sealed {
            return Err(format!(
                "anonymous path {path} must be registered in Plugin::build, before AuthPlugin starts"
            )
            .into());
        }
        set(&mut registry).insert(path.to_owned());
        Ok(())
    }

    /// 封存登记表并与配置核对：与 `auth.required_paths` 同名的登记直接拒绝，去重后合并登录页并校验总规则数上限。
    pub(crate) fn seal(
        &self,
        config: &AuthConfig,
        login_pages: BTreeMap<GuardName, LoginPage>,
    ) -> PluginResult<Registered> {
        let mut registry = self.state.lock().map_err(|_| UNAVAILABLE)?;
        registry.sealed = true;
        let mut exact = registry.exact.clone();
        exact.extend(login_pages.values().map(|page| page.login.clone()));
        // 标记 `public` 的 procedure 与传输端点由 `PathPolicy` 按方法动态匹配，不计入 64 条静态路径规则配额。
        let conflict = registry
            .prefixes
            .iter()
            .chain(&exact)
            .find(|path| config.required_paths.contains(path));
        if let Some(conflict) = conflict {
            return Err(PluginError::config(format!(
                "path {conflict} is registered as anonymous by a plugin and also listed in auth.required_paths: remove it from auth.required_paths"
            )));
        }
        let added = |paths: &BTreeSet<String>| -> Vec<String> {
            paths
                .iter()
                .filter(|path| !config.anonymous_paths.contains(path))
                .cloned()
                .collect()
        };
        let registered = Registered {
            prefixes: added(&registry.prefixes),
            exact: added(&exact),
            login_pages,
        };
        let total = config.anonymous_paths.len()
            + config.required_paths.len()
            + registered.prefixes.len()
            + registered.exact.len();
        if total > MAX_PATH_RULES {
            return Err(format!(
                "authentication path rules exceed {MAX_PATH_RULES} entries including plugin-registered anonymous paths"
            )
            .into());
        }
        Ok(registered)
    }
}
