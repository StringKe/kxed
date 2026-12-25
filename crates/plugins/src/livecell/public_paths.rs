//! Livecell 公共静态资源、WS 握手/能力发现与 SSE 探针的匿名路径自动登记及预检。

use kxed_core::http::Method;
use kxed_core::plugin::{PluginBuild, PluginError, PluginResult, ProcessLocalProbe};

/// 登录页、WS 握手/能力发现、SSE 探针与静态资产统一登记为匿名；`POST` 命令与上传端点仍要求认证。
fn paths(endpoint: &str) -> ([String; 1], [String; 4], [String; 2]) {
    let base = endpoint.trim_end_matches('/');
    let root = if base.is_empty() { "/" } else { base };
    (
        [format!("{base}/assets")],
        [
            format!("{base}/style.css"),
            format!("{base}/runtime.js"),
            format!("{base}/favicon.svg"),
            format!("{base}/locale"),
        ],
        [root.to_owned(), format!("{base}/stream")],
    )
}

pub(super) fn register(endpoint: &str, ctx: &PluginBuild) -> PluginResult {
    let Some(registry) = ctx.app_state().get::<crate::auth::AnonymousPaths>() else {
        return Ok(());
    };
    let (prefixes, exacts, get_exacts) = paths(endpoint);
    for prefix in &prefixes {
        registry.register(prefix)?;
    }
    for exact in &exacts {
        registry.register_exact(exact)?;
    }
    for path in &get_exacts {
        registry.register_method_exact(Method::GET, path)?;
    }
    Ok(())
}

pub(super) fn check(endpoint: &str, probe: &ProcessLocalProbe) -> PluginResult {
    if !probe.is_registered::<crate::auth::AuthPlugin>() {
        return Ok(());
    }
    let auth = probe.config::<crate::auth::AuthConfig>()?;
    let (prefixes, exacts, get_exacts) = paths(endpoint);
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
    Ok(())
}
