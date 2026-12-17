use crate::auth::config::MAX_PATH_RULES;
use crate::auth::plugin::LoginPage;
use crate::auth::AuthConfig;
use axum::http::Method;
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
    method_exact: BTreeSet<(String, String)>,
    passthrough_prefixes: BTreeSet<String>,
    passthrough_exact: BTreeSet<String>,
    sealed: bool,
}

/// 单条匿名或透传放行规则：`Prefix` 覆盖段边界子树，`Exact` 覆盖任意方法的精确路径，`MethodExact` 仅覆盖指定 HTTP 方法的精确路径；`Passthrough*` 同时跳过凭据校验。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnonymousRule<'a> {
    Prefix(&'a str),
    Exact(&'a str),
    MethodExact(&'a str, &'a str),
    PassthroughPrefix(&'a str),
    PassthroughExact(&'a str),
}

#[derive(Default)]
pub(crate) struct Registered {
    prefixes: Vec<String>,
    exact: Vec<String>,
    method_exact: Vec<(String, String)>,
    passthrough_prefixes: Vec<String>,
    passthrough_exact: Vec<String>,
    pub(crate) login_pages: BTreeMap<GuardName, LoginPage>,
}

impl Registered {
    pub(crate) fn rules(&self) -> Vec<AnonymousRule<'_>> {
        let prefixes = self.prefixes.iter().map(|p| AnonymousRule::Prefix(p));
        let exact = self.exact.iter().map(|p| AnonymousRule::Exact(p));
        let method_exact = self
            .method_exact
            .iter()
            .map(|(m, p)| AnonymousRule::MethodExact(m, p));
        let pt_prefixes = self
            .passthrough_prefixes
            .iter()
            .map(|p| AnonymousRule::PassthroughPrefix(p));
        let pt_exact = self
            .passthrough_exact
            .iter()
            .map(|p| AnonymousRule::PassthroughExact(p));
        prefixes
            .chain(exact)
            .chain(method_exact)
            .chain(pt_prefixes)
            .chain(pt_exact)
            .collect()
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

    /// 登记仅对指定 HTTP 方法生效的精确匿名路径，其余方法（如同路径的 `POST` 命令）仍遵循 `auth.default_policy`。
    pub fn register_method_exact(&self, method: Method, path: &str) -> PluginResult {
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
        registry
            .method_exact
            .insert((method.as_str().to_owned(), path.to_owned()));
        Ok(())
    }

    /// 登记透传路径前缀：跳过 `AuthLayer` 的凭据提取与校验，将原始 `Authorization` 头交由下游自验。
    pub fn register_passthrough(&self, prefix: &str) -> PluginResult {
        self.insert(prefix, |registry| &mut registry.passthrough_prefixes)
    }

    /// 登记单条精确透传路径，仅该路径本身跳过 `AuthLayer` 的凭据提取与校验。
    pub fn register_passthrough_exact(&self, path: &str) -> PluginResult {
        self.insert(path, |registry| &mut registry.passthrough_exact)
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
            .chain(registry.method_exact.iter().map(|(_, path)| path))
            .chain(&registry.passthrough_prefixes)
            .chain(&registry.passthrough_exact)
            .find(|path| config.required_paths.contains(path));
        if let Some(conflict) = conflict {
            return Err(PluginError::config(format!(
                "path {conflict} is registered as anonymous/passthrough by a plugin and also listed in auth.required_paths: remove it from auth.required_paths"
            )));
        }
        let passthrough_conflict = registry
            .passthrough_prefixes
            .iter()
            .chain(&registry.passthrough_exact)
            .find(|path| {
                config.anonymous_paths.contains(path)
                    || registry.prefixes.contains(*path)
                    || exact.contains(*path)
                    || registry.method_exact.iter().any(|(_, p)| p == *path)
            });
        if let Some(conflict) = passthrough_conflict {
            return Err(PluginError::config(format!(
                "path {conflict} is registered as both anonymous and passthrough"
            )));
        }
        let added = |paths: &BTreeSet<String>, existing: &[String]| -> Vec<String> {
            paths
                .iter()
                .filter(|path| !existing.contains(path))
                .cloned()
                .collect()
        };
        let method_exact: Vec<(String, String)> = registry
            .method_exact
            .iter()
            .filter(|(_, path)| !config.anonymous_paths.contains(path) && !exact.contains(path))
            .cloned()
            .collect();
        let registered = Registered {
            prefixes: added(&registry.prefixes, &config.anonymous_paths),
            exact: added(&exact, &config.anonymous_paths),
            method_exact,
            passthrough_prefixes: added(&registry.passthrough_prefixes, &config.passthrough_paths),
            passthrough_exact: added(&registry.passthrough_exact, &config.passthrough_paths),
            login_pages,
        };
        let total = config.anonymous_paths.len()
            + config.required_paths.len()
            + config.passthrough_paths.len()
            + registered.prefixes.len()
            + registered.exact.len()
            + registered.method_exact.len()
            + registered.passthrough_prefixes.len()
            + registered.passthrough_exact.len();
        if total > MAX_PATH_RULES {
            return Err(format!(
                "authentication path rules exceed {MAX_PATH_RULES} entries including plugin-registered anonymous paths"
            )
            .into());
        }
        Ok(registered)
    }
}
