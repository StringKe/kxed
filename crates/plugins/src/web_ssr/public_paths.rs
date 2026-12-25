use crate::web_ssr::config::{WebSsrConfig, parse_anonymous_cache_control, validate_origin};
#[cfg(feature = "auth")]
use crate::web_ssr::cors_exempt::collect_cors_exempt_paths;
use crate::web_ssr::csp::validate_csp_policy;
use kxed_core::is_path_rule;
use kxed_core::plugin::{PluginBuild, PluginError, PluginResult, ProcessLocalProbe};
use std::path::Path;

/// 校验 `WebSsrPlugin` 的核心配置项（`mount_path`、`origin`、`csp_policy`、`anonymous_cache_control`、`dir`），供 `check_type_config` 与 `check_config` 共用。
pub(crate) fn validate_effective_config(
    mount_path: &str,
    origin: Option<&str>,
    csp_policy: Option<&str>,
    anonymous_cache_control: Option<&str>,
    dir: Option<&Path>,
) -> PluginResult {
    if !is_path_rule(mount_path) {
        return Err(PluginError::config(format!(
            "WebSsrPlugin mount_path {mount_path:?} is not a valid path rule"
        )));
    }
    if let Some(origin) = origin {
        validate_origin(origin).map_err(|err| PluginError::config(err.to_string()))?;
    }
    if let Some(policy) = csp_policy {
        validate_csp_policy(policy).map_err(PluginError::config)?;
    }
    if let Some(cache_control) = anonymous_cache_control {
        parse_anonymous_cache_control(cache_control).map_err(PluginError::config)?;
    }
    let dir = dir
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or_else(|| PluginError::config("web_ssr.dir must be configured"))?;
    if !dir.is_dir() {
        return Err(PluginError::config(format!(
            "web_ssr.dir {} is not an existing directory",
            dir.display()
        )));
    }
    Ok(())
}

/// 收集 `WebSsrPlugin` 需要向 `AnonymousPaths` 登记的匿名路径前缀与精确路径。
/// 挂载在 `"/"` 时不登记 `"/"` 前缀以防洞穿同进程 `/api/*`，仅登记 `GET /` 与静态资源/PWA 根文件。
#[cfg(feature = "auth")]
pub(crate) fn anonymous_rules(
    mount_path: &str,
    dir: Option<&Path>,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mount = mount_path.trim_end_matches('/');
    if !mount.is_empty() {
        return (vec![mount.to_owned()], Vec::new(), Vec::new());
    }
    let exempt = collect_cors_exempt_paths(mount_path, dir);
    (exempt.prefixes, exempt.exact_paths, vec!["/".to_owned()])
}

/// 在 `build` 阶段向 `AuthPlugin` 提供的 `AnonymousPaths` 登记公开前端入口与静态资产路径。
pub(crate) fn register_anonymous(
    ctx: &PluginBuild,
    public: bool,
    mount_path: &str,
    dir: Option<&Path>,
) -> PluginResult {
    #[cfg(feature = "auth")]
    if public {
        if let Some(registry) = ctx.app_state().get::<crate::auth::AnonymousPaths>() {
            let (prefixes, exacts, get_exacts) = anonymous_rules(mount_path, dir);
            for prefix in &prefixes {
                registry.register(prefix)?;
            }
            for exact in &exacts {
                registry.register_exact(exact)?;
            }
            for path in &get_exacts {
                registry.register_method_exact(axum::http::Method::GET, path)?;
            }
        }
    }
    #[cfg(not(feature = "auth"))]
    let _ = (ctx, public, mount_path, dir);
    Ok(())
}

/// 预检核对 `WebSsrPlugin` 公开路径是否与 `auth.required_paths` 冲突。
pub(crate) fn check_anonymous_conflicts(
    probe: &ProcessLocalProbe,
    public: bool,
    mount_path: &str,
    dir: Option<&Path>,
) -> PluginResult {
    #[cfg(feature = "auth")]
    if public && probe.is_registered::<crate::auth::AuthPlugin>() {
        let auth = probe.config::<crate::auth::AuthConfig>()?;
        let (prefixes, exacts, get_exacts) = anonymous_rules(mount_path, dir);
        if let Some(conflict) = prefixes
            .iter()
            .chain(&exacts)
            .chain(&get_exacts)
            .find(|path| auth.required_paths.contains(*path))
        {
            return Err(PluginError::config(format!(
                "path {conflict} is registered as anonymous/passthrough by a plugin and also listed in auth.required_paths: remove it from auth.required_paths"
            )));
        }
    }
    #[cfg(not(feature = "auth"))]
    let _ = (probe, public, mount_path, dir);
    Ok(())
}

pub(crate) fn effective_public(override_val: Option<bool>, config: &WebSsrConfig) -> bool {
    override_val.unwrap_or(config.public)
}
