use crate::config::MAX_PATH_RULES;
use crate::AuthConfig;
use kxed_core::is_path_rule;
use kxed_core::plugin::{PluginError, PluginResult};
use std::collections::BTreeSet;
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
    guest_login: Option<GuestLogin>,
    sealed: bool,
}

/// 要求身份的路径拒绝未登录的浏览器页面导航时去的登录页，`parameter` 是带回原地址的查询参数名。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GuestLogin {
    pub(crate) path: String,
    pub(crate) parameter: String,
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
    pub(crate) guest_login: Option<GuestLogin>,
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

    /// 登记登录页：未登录的 GET 或 HEAD 页面导航（`Accept` 含 `text/html`、不带 bearer token）落在要求身份的路径上时，
    /// 认证层 302 到 `login?<parameter>=<原路径与查询串>`，其余请求仍是 401。只能有一个登录页，登录页本身另经 `register_exact` 匿名。
    pub fn redirect_guests_to(&self, login: &str, parameter: &str) -> PluginResult {
        if !is_path_rule(login)
            || parameter.is_empty()
            || !parameter
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Err(format!("guest login {login:?} with parameter {parameter:?} must be a path rule and an ASCII parameter name").into());
        }
        let mut registry = self.state.lock().map_err(|_| UNAVAILABLE)?;
        if registry.sealed {
            return Err(format!(
                "guest login {login} must be registered in Plugin::build, before AuthPlugin starts"
            )
            .into());
        }
        let target = GuestLogin {
            path: login.to_owned(),
            parameter: parameter.to_owned(),
        };
        match &registry.guest_login {
            Some(existing) if *existing != target => Err(format!(
                "guest login {login} conflicts with the registered {}",
                existing.path
            )
            .into()),
            _ => {
                registry.guest_login = Some(target);
                Ok(())
            }
        }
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
            guest_login: registry.guest_login.clone(),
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
