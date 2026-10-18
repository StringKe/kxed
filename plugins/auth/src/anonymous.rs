use crate::config::MAX_PATH_RULES;
use crate::AuthConfig;
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::{is_path_rule, GuardName};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

/// 其他 plugin 自己挂载、必须匿名可达的路径，与 `auth.anonymous_paths` 合并成同一张路径策略表。
/// AuthPlugin 在 build 期放进 AppState；依赖 [`AuthCapability`](crate::AuthCapability) 的 plugin 在自己的 `build` 里登记，
/// AuthPlugin 的 `start` 读取后封存，之后的登记失败，路由路径因此只在挂载它的 plugin 里写一次。
#[derive(Default)]
pub struct AnonymousPaths {
    state: Mutex<Registry>,
}

#[derive(Default)]
struct Registry {
    prefixes: BTreeSet<String>,
    exact: BTreeSet<String>,
    /// 键 `None` 是 `auth.default_guard`，build 期还读不到配置，封存时才解析成 guard 名。
    login_pages: BTreeMap<Option<GuardName>, String>,
    sealed: bool,
}

/// 一条匿名规则：`Prefix` 覆盖自身与段边界下的子路径，`Exact` 只覆盖这一个路径，不含子路径与尾斜杠形式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnonymousRule<'a> {
    Prefix(&'a str),
    Exact(&'a str),
}

/// 封存时得到的登记结果，已去掉 `auth.anonymous_paths` 已经覆盖的条目。
pub(crate) struct Registered {
    prefixes: Vec<String>,
    exact: Vec<String>,
    pub(crate) login_pages: BTreeMap<GuardName, String>,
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
    /// 登记一个前缀：前缀下其他 plugin 或应用挂的路由也随之匿名，只用于整棵子树都公开的挂载点。
    pub fn register(&self, prefix: &str) -> PluginResult {
        self.insert(prefix, |registry| &mut registry.prefixes)
    }

    /// 登记一个精确路径：只有这个路径匿名，挂在它之下的应用路由仍按 `auth.default_policy` 判定。
    pub fn register_exact(&self, path: &str) -> PluginResult {
        self.insert(path, |registry| &mut registry.exact)
    }

    /// 登记 `guard`（`None` 为 `auth.default_guard`）的登录页并把它精确登记为匿名，规则见 [`AuthGuard::with_login_page`](crate::AuthGuard::with_login_page)；
    /// 供在 `Plugin::build` 里挂载登录页的 plugin 使用，预检用 [`AuthConfig::check_login_page`]。每个 guard 至多一个登录页。
    pub fn register_login_page(&self, guard: Option<&GuardName>, login: &str) -> PluginResult {
        check_login_path(login)?;
        let mut registry = self.state.lock().map_err(|_| UNAVAILABLE)?;
        if registry.sealed {
            return Err(format!(
                "login page {login} must be registered in Plugin::build, before AuthPlugin starts"
            )
            .into());
        }
        let key = guard.cloned();
        if let Some(existing) = registry.login_pages.get(&key).filter(|path| *path != login) {
            return Err(
                format!("login page {login} conflicts with the registered {existing}").into(),
            );
        }
        registry.exact.insert(login.to_owned());
        registry.login_pages.insert(key, login.to_owned());
        Ok(())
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

    /// 与 `auth.required_paths` 同名的登记在启动时拒绝，不静默改写显式配置；配置里已有的匿名前缀覆盖同名登记。
    pub(crate) fn seal(&self, config: &AuthConfig) -> PluginResult<Registered> {
        let mut registry = self.state.lock().map_err(|_| UNAVAILABLE)?;
        registry.sealed = true;
        let mut login_pages = BTreeMap::new();
        for (guard, login) in &registry.login_pages {
            config.check_login_page(login)?;
            let guard = guard
                .clone()
                .unwrap_or_else(|| config.default_guard.clone());
            if let Some(existing) = login_pages.insert(guard.clone(), login.clone()) {
                if existing != *login {
                    return Err(format!(
                        "guard {guard} has two login pages: {existing} and {login}"
                    )
                    .into());
                }
            }
        }
        let conflict = registry
            .prefixes
            .iter()
            .chain(&registry.exact)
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
            exact: added(&registry.exact),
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

fn check_login_path(login: &str) -> PluginResult {
    if is_path_rule(login) {
        return Ok(());
    }
    Err(
        format!("login page {login:?} is not a path rule accepted by kxed_core::is_path_rule")
            .into(),
    )
}

impl AuthConfig {
    /// 登录页本身要求身份时每次打开都 302 回自己；登录页按精确路径匿名，只有同名的 `auth.required_paths` 能收紧它。
    /// AuthPlugin 的预检与启动封存用这同一个判定；在 `build` 里经 [`AnonymousPaths::register_login_page`] 登记登录页的 plugin
    /// 在自己的 `check_config` 里对同一地址调用它，`config check` 才能给出与启动相同的结论。
    pub fn check_login_page(&self, login: &str) -> PluginResult {
        check_login_path(login)?;
        if !self.required_paths.iter().any(|path| path == login) {
            return Ok(());
        }
        Err(PluginError::config(format!(
            "login page {login} must stay reachable without signing in: remove it from auth.required_paths"
        )))
    }
}
