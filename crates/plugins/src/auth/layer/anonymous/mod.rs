mod validate;
pub(crate) use validate::Registered;
pub(crate) use validate::normalize_host_scope;

use crate::auth::AuthConfig;
use crate::auth::plugin::LoginPage;
use kxed_core::http::Method;
use kxed_core::plugin::PluginResult;
use kxed_core::{GuardName, is_path_rule};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

/// 供依赖 [`crate::auth::AuthCapability`] 的插件在 `Plugin::build` 阶段注册公开路由的匿名/透传路径登记表，支持可选 Host 作用域隔离。
#[derive(Default)]
pub struct AnonymousPaths {
    state: Mutex<Registry>,
}

/// 绑定到单个 Host 的 [`AnonymousPaths`] 视图，登记的规则仅在请求主机名匹配该 Host 时生效，绝不洞穿其他站点。
pub struct HostAnonymousPaths<'a> {
    registry: &'a AnonymousPaths,
    host: &'a str,
}

#[derive(Default)]
pub(super) struct Registry {
    pub(super) prefixes: BTreeSet<String>,
    pub(super) exact: BTreeSet<String>,
    pub(super) method_exact: BTreeSet<(String, String)>,
    pub(super) passthrough_prefixes: BTreeSet<String>,
    pub(super) passthrough_exact: BTreeSet<String>,
    pub(super) passthrough_method_exact: BTreeSet<(String, String)>,
    pub(super) host_prefixes: BTreeSet<(String, String)>,
    pub(super) host_exact: BTreeSet<(String, String)>,
    pub(super) host_method_exact: BTreeSet<(String, String, String)>,
    pub(super) host_passthrough_prefixes: BTreeSet<(String, String)>,
    pub(super) host_passthrough_exact: BTreeSet<(String, String)>,
    pub(super) host_passthrough_method_exact: BTreeSet<(String, String, String)>,
    pub(super) sealed: bool,
}

/// 单条匿名或透传放行规则：显式区分全局/Host 作用域以及 `Anonymous`（仍解析合法凭据）与 `Passthrough`（完全跳过凭据校验）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnonymousRule<'a> {
    Prefix(&'a str),
    Exact(&'a str),
    MethodExact(&'a str, &'a str),
    PassthroughPrefix(&'a str),
    PassthroughExact(&'a str),
    PassthroughMethodExact(&'a str, &'a str),
    HostPrefix {
        host: &'a str,
        prefix: &'a str,
    },
    HostExact {
        host: &'a str,
        path: &'a str,
    },
    HostMethodExact {
        host: &'a str,
        method: &'a str,
        path: &'a str,
    },
    HostPassthroughPrefix {
        host: &'a str,
        prefix: &'a str,
    },
    HostPassthroughExact {
        host: &'a str,
        path: &'a str,
    },
    HostPassthroughMethodExact {
        host: &'a str,
        method: &'a str,
        path: &'a str,
    },
}

const UNAVAILABLE: &str = "anonymous path registry is unavailable";

impl AnonymousPaths {
    /// 获取绑定到指定 Host 的登记视图，防止 A 站点匿名规则洞穿 B 站点的 `SiteAuthPolicy::Required`。
    pub fn for_host<'a>(&'a self, host: &'a str) -> HostAnonymousPaths<'a> {
        HostAnonymousPaths {
            registry: self,
            host,
        }
    }

    /// 登记全局公开路径前缀，仅适用于整棵子树均公开可达的插件挂载点。
    pub fn register(&self, prefix: &str) -> PluginResult {
        self.insert_path(prefix, |registry, path| {
            registry.prefixes.insert(path);
        })
    }

    /// 登记全局单条精确匿名路径，挂在其下的子路由仍遵循 `auth.default_policy`。
    pub fn register_exact(&self, path: &str) -> PluginResult {
        self.insert_path(path, |registry, path| {
            registry.exact.insert(path);
        })
    }

    /// 登记全局仅对指定 HTTP 方法生效的精确匿名路径，其余方法仍遵循 `auth.default_policy`。
    pub fn register_method_exact(&self, method: Method, path: &str) -> PluginResult {
        let method = method.as_str().to_owned();
        self.insert_path(path, |registry, path| {
            registry.method_exact.insert((method, path));
        })
    }

    /// 登记全局透传路径前缀：跳过 `AuthLayer` 的凭据提取与校验，将原始 `Authorization` 头交由下游自验。
    pub fn register_passthrough(&self, prefix: &str) -> PluginResult {
        self.insert_path(prefix, |registry, path| {
            registry.passthrough_prefixes.insert(path);
        })
    }

    /// 登记全局单条精确透传路径，仅该路径本身跳过 `AuthLayer` 的凭据提取与校验。
    pub fn register_passthrough_exact(&self, path: &str) -> PluginResult {
        self.insert_path(path, |registry, path| {
            registry.passthrough_exact.insert(path);
        })
    }

    /// 登记全局仅对指定 HTTP 方法生效的精确透传路径。
    pub fn register_passthrough_method_exact(&self, method: Method, path: &str) -> PluginResult {
        let method = method.as_str().to_owned();
        self.insert_path(path, |registry, path| {
            registry.passthrough_method_exact.insert((method, path));
        })
    }

    /// 登记仅对指定 Host 生效的匿名路径前缀。
    pub fn register_for_host(&self, host: &str, prefix: &str) -> PluginResult {
        let host = normalize_host_scope(host)?;
        self.insert_path(prefix, |registry, path| {
            registry.host_prefixes.insert((host, path));
        })
    }

    /// 登记仅对指定 Host 生效的精确匿名路径。
    pub fn register_exact_for_host(&self, host: &str, path: &str) -> PluginResult {
        let host = normalize_host_scope(host)?;
        self.insert_path(path, |registry, path| {
            registry.host_exact.insert((host, path));
        })
    }

    /// 登记仅对指定 Host 与 HTTP 方法生效的精确匿名路径。
    pub fn register_method_exact_for_host(
        &self,
        host: &str,
        method: Method,
        path: &str,
    ) -> PluginResult {
        let host = normalize_host_scope(host)?;
        let method = method.as_str().to_owned();
        self.insert_path(path, |registry, path| {
            registry.host_method_exact.insert((host, method, path));
        })
    }

    /// 登记仅对指定 Host 生效的透传路径前缀。
    pub fn register_passthrough_for_host(&self, host: &str, prefix: &str) -> PluginResult {
        let host = normalize_host_scope(host)?;
        self.insert_path(prefix, |registry, path| {
            registry.host_passthrough_prefixes.insert((host, path));
        })
    }

    /// 登记仅对指定 Host 生效的精确透传路径。
    pub fn register_passthrough_exact_for_host(&self, host: &str, path: &str) -> PluginResult {
        let host = normalize_host_scope(host)?;
        self.insert_path(path, |registry, path| {
            registry.host_passthrough_exact.insert((host, path));
        })
    }

    /// 登记仅对指定 Host 与 HTTP 方法生效的精确透传路径。
    pub fn register_passthrough_method_exact_for_host(
        &self,
        host: &str,
        method: Method,
        path: &str,
    ) -> PluginResult {
        let host = normalize_host_scope(host)?;
        let method = method.as_str().to_owned();
        self.insert_path(path, |registry, path| {
            registry
                .host_passthrough_method_exact
                .insert((host, method, path));
        })
    }

    fn insert_path(&self, path: &str, apply: impl FnOnce(&mut Registry, String)) -> PluginResult {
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
        apply(&mut registry, path.to_owned());
        Ok(())
    }

    /// 封存登记表并与配置核对：拒绝与 `auth.required_paths` 冲突及同域匿名/透传冲突，并校验总规则数上限。
    pub(crate) fn seal(
        &self,
        config: &AuthConfig,
        login_pages: BTreeMap<GuardName, LoginPage>,
    ) -> PluginResult<Registered> {
        let mut registry = self.state.lock().map_err(|_| UNAVAILABLE)?;
        registry.sealed = true;
        validate::seal_registry(&registry, config, login_pages)
    }
}

impl HostAnonymousPaths<'_> {
    pub fn register(&self, prefix: &str) -> PluginResult {
        self.registry.register_for_host(self.host, prefix)
    }

    pub fn register_exact(&self, path: &str) -> PluginResult {
        self.registry.register_exact_for_host(self.host, path)
    }

    pub fn register_method_exact(&self, method: Method, path: &str) -> PluginResult {
        self.registry
            .register_method_exact_for_host(self.host, method, path)
    }

    pub fn register_passthrough(&self, prefix: &str) -> PluginResult {
        self.registry
            .register_passthrough_for_host(self.host, prefix)
    }

    pub fn register_passthrough_exact(&self, path: &str) -> PluginResult {
        self.registry
            .register_passthrough_exact_for_host(self.host, path)
    }

    pub fn register_passthrough_method_exact(&self, method: Method, path: &str) -> PluginResult {
        self.registry
            .register_passthrough_method_exact_for_host(self.host, method, path)
    }
}
