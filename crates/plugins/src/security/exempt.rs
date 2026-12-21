//! 跨插件安全豁免路径注册表（CORS / WebSocket Origin / CSRF）与宿主管线挂点槽位。

use kxed_core::plugin::{PluginError, PluginResult, PublicHttpGraphs};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

const MAX_EXEMPT_PATHS: usize = 64;

#[derive(Default)]
struct PrefixExactRegistry {
    prefixes: BTreeSet<String>,
    exact: BTreeSet<String>,
    sealed: bool,
}

#[derive(Default)]
struct ExactOnlyRegistry {
    exact: BTreeSet<String>,
    sealed: bool,
}

fn validate_path(kind: &str, path: &str) -> PluginResult {
    if !kxed_core::is_path_rule(path) || path == "/" {
        return Err(PluginError::config(format!(
            "{kind} path {path:?} must be a non-root canonical path without trailing slash, dot segments, or percent escapes"
        )));
    }
    Ok(())
}

/// 供下游插件在 `Plugin::build` 阶段注册 CORS 豁免前缀与精确路径，在 `SecurityPlugin::start` 时与 `security.cors` 合并封存。
#[derive(Default)]
pub struct CorsExemptPaths {
    state: Mutex<PrefixExactRegistry>,
}

impl CorsExemptPaths {
    /// 登记绕过 CORS 层的路径前缀（按段边界匹配，避免对静态资产注入 `Vary: Origin`）。
    pub fn register_prefix(&self, prefix: &str) -> PluginResult {
        validate_path("CORS exempt prefix", prefix)?;
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.sealed {
            return Err(PluginError::message(format!(
                "CORS exempt prefix {prefix} must be registered in Plugin::build, before SecurityPlugin starts"
            )));
        }
        guard.prefixes.insert(prefix.to_owned());
        Ok(())
    }

    /// 登记绕过 CORS 层的精确路径（如 `/sw.js`、`/manifest.webmanifest`）。
    pub fn register_exact(&self, path: &str) -> PluginResult {
        validate_path("CORS exempt", path)?;
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.sealed {
            return Err(PluginError::message(format!(
                "CORS exempt path {path} must be registered in Plugin::build, before SecurityPlugin starts"
            )));
        }
        guard.exact.insert(path.to_owned());
        Ok(())
    }

    pub(crate) fn seal(&self) -> PluginResult<(Vec<String>, Vec<String>)> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.sealed = true;
        if guard.prefixes.len() > MAX_EXEMPT_PATHS || guard.exact.len() > MAX_EXEMPT_PATHS {
            return Err(PluginError::config(format!(
                "CORS exempt path registrations must contain at most {MAX_EXEMPT_PATHS} entries per kind"
            )));
        }
        Ok((
            guard.prefixes.iter().cloned().collect(),
            guard.exact.iter().cloned().collect(),
        ))
    }
}

/// 供下游插件在 `Plugin::build` 阶段注册 WebSocket 握手 `Origin` 校验豁免精确路径，在 `SecurityPlugin::start` 时合并封存。
#[derive(Default)]
pub struct WsOriginExemptPaths {
    state: Mutex<ExactOnlyRegistry>,
}

impl WsOriginExemptPaths {
    /// 登记豁免 WebSocket 握手 `Origin` 校验的精确路径（仅适用于非浏览器服务端长连接端点）。
    pub fn register_exact(&self, path: &str) -> PluginResult {
        validate_path("WebSocket origin exempt", path)?;
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.sealed {
            return Err(PluginError::message(format!(
                "WebSocket origin exempt path {path} must be registered in Plugin::build, before SecurityPlugin starts"
            )));
        }
        guard.exact.insert(path.to_owned());
        Ok(())
    }

    pub(crate) fn seal(&self) -> PluginResult<Vec<String>> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.sealed = true;
        if guard.exact.len() > MAX_EXEMPT_PATHS {
            return Err(PluginError::config(format!(
                "WebSocket origin exempt path registrations must contain at most {MAX_EXEMPT_PATHS} entries"
            )));
        }
        Ok(guard.exact.iter().cloned().collect())
    }
}

/// 供下游插件在 `Plugin::build` 阶段注册无状态 CSRF 豁免前缀与精确路径（如外部 Webhook 或 OAuth 令牌端点），在 `SecurityPlugin::start` 时合并封存。
#[derive(Default)]
pub struct CsrfExemptPaths {
    state: Mutex<PrefixExactRegistry>,
}

impl CsrfExemptPaths {
    /// 登记绕过无状态 CSRF 校验的路径前缀（按段边界匹配，同步核验未解码路径防编码绕过）。
    pub fn register_prefix(&self, prefix: &str) -> PluginResult {
        validate_path("CSRF exempt prefix", prefix)?;
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.sealed {
            return Err(PluginError::message(format!(
                "CSRF exempt prefix {prefix} must be registered in Plugin::build, before SecurityPlugin starts"
            )));
        }
        guard.prefixes.insert(prefix.to_owned());
        Ok(())
    }

    /// 登记绕过无状态 CSRF 校验的精确路径（同步核验未解码路径防编码绕过）。
    pub fn register_exact(&self, path: &str) -> PluginResult {
        validate_path("CSRF exempt", path)?;
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.sealed {
            return Err(PluginError::message(format!(
                "CSRF exempt path {path} must be registered in Plugin::build, before SecurityPlugin starts"
            )));
        }
        guard.exact.insert(path.to_owned());
        Ok(())
    }

    pub(crate) fn seal(&self) -> PluginResult<(Vec<String>, Vec<String>)> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.sealed = true;
        if guard.prefixes.len() > MAX_EXEMPT_PATHS || guard.exact.len() > MAX_EXEMPT_PATHS {
            return Err(PluginError::config(format!(
                "CSRF exempt path registrations must contain at most {MAX_EXEMPT_PATHS} entries per kind"
            )));
        }
        Ok((
            guard.prefixes.iter().cloned().collect(),
            guard.exact.iter().cloned().collect(),
        ))
    }
}

/// 封存后的全插件安全豁免路径集合。
#[derive(Default)]
pub(crate) struct PluginPathExemptions {
    pub(crate) cors_prefixes: Vec<String>,
    pub(crate) cors_paths: Vec<String>,
    pub(crate) ws_paths: Vec<String>,
    pub(crate) csrf_prefixes: Vec<String>,
    pub(crate) csrf_paths: Vec<String>,
}

type GraphTransform = Box<dyn FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static>;

#[derive(Default)]
struct HooksInner {
    outer: Option<GraphTransform>,
    after_host_guard: Option<GraphTransform>,
}

/// 宿主（`TransportPlugin`）在 `SealedHttpPipeline` 封口前向 `HttpStage::Security` 注入外层维护守卫与 `SitePolicyLayer` 的内部槽位。
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct SecurityPipelineHooks {
    inner: Arc<Mutex<HooksInner>>,
}

impl SecurityPipelineHooks {
    /// 注入挂在 `HttpStage::Security` 最外侧（`HttpStage::ErrorPages` 内侧）的变换（用于维护守卫 503）。
    pub fn set_outer(
        &self,
        transform: impl FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static,
    ) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .outer = Some(Box::new(transform));
    }

    /// 注入挂在 `OriginSecretGuard` / 代理头解析 / `HostGuard` / `HttpsRedirect` 之后的变换（用于 `SitePolicyLayer`）。
    pub fn set_after_host_guard(
        &self,
        transform: impl FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static,
    ) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .after_host_guard = Some(Box::new(transform));
    }

    pub(crate) fn take_outer(&self) -> Option<GraphTransform> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .outer
            .take()
    }

    pub(crate) fn take_after_host_guard(&self) -> Option<GraphTransform> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .after_host_guard
            .take()
    }
}
