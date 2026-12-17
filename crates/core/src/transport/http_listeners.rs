//! 独立业务/内部 HTTP 监听服务声明与插件注册表：挂到独立端口而非主业务或运维探针路由表。

use super::reserved::claims_reserved_http_path;
use crate::plugin::{PluginError, PluginResult};
use axum::Router;
use parking_lot::Mutex;
use std::net::SocketAddr;
use std::sync::Arc;

/// 独立 HTTP 监听的服务声明：携带独立 Axum `Router`、可选代码显式绑定地址与仅限回环约束。
pub struct HttpListenerService {
    router: Router,
    bind: Option<SocketAddr>,
    loopback_only: bool,
}

impl std::fmt::Debug for HttpListenerService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpListenerService")
            .field("bind", &self.bind)
            .field("loopback_only", &self.loopback_only)
            .finish_non_exhaustive()
    }
}

impl HttpListenerService {
    /// 以独立 Axum `Router` 创建监听服务，默认从 `server.http.listeners.<name>.bind` 读取绑定地址。
    pub fn new(router: Router) -> Self {
        Self {
            router,
            bind: None,
            loopback_only: false,
        }
    }

    /// 显式指定绑定地址，优先级高于 `server.http.listeners.<name>.bind`。
    #[must_use]
    pub fn with_bind_addr(mut self, addr: SocketAddr) -> Self {
        self.bind = Some(addr);
        self
    }

    /// 启用后强制校验最终绑定地址必须是回环地址（`127.0.0.0/8` 或 `::1`），否则在绑定前以配置错误拒绝。
    #[must_use]
    pub fn with_loopback_only(mut self, loopback_only: bool) -> Self {
        self.loopback_only = loopback_only;
        self
    }

    pub fn bind_addr(&self) -> Option<SocketAddr> {
        self.bind
    }

    pub fn is_loopback_only(&self) -> bool {
        self.loopback_only
    }

    pub fn router(&self) -> &Router {
        &self.router
    }

    pub fn into_parts(self) -> (Router, Option<SocketAddr>, bool) {
        (self.router, self.bind, self.loopback_only)
    }
}

/// 已登记到框架状态的一条具名独立 HTTP 监听。
#[derive(Debug)]
pub struct RegisteredHttpListener {
    pub name: String,
    pub service: HttpListenerService,
}

/// 进程内独立 HTTP 监听注册表：由宿主以 framework state 注入，供 plugin 在 `start` 登记独立监听。
/// 这些监听不经过主路由 `PublicHttpGraphs`，也不挂载到运维端口，由宿主 `TransportPlugin` 统一绑定与优雅关闭。
#[derive(Clone, Default)]
pub struct ExtraHttpListeners {
    inner: Arc<Mutex<Registry>>,
}

#[derive(Default)]
struct Registry {
    entries: Vec<RegisteredHttpListener>,
    sealed: bool,
}

impl ExtraHttpListeners {
    /// 登记一条具名独立 HTTP 监听：名称限 `1..=64` 位 `[a-z0-9_]`，拒绝重名与占用 `/healthz`/`/readyz`/`/metrics`。
    pub fn register(&self, name: impl Into<String>, service: HttpListenerService) -> PluginResult {
        let name = name.into();
        if !is_valid_listener_name(&name) {
            return Err(PluginError::config(format!(
                "http listener `{name}` is invalid: listener names use 1..=64 of [a-z0-9_]"
            )));
        }
        if claims_reserved_http_path(&service.router) {
            return Err(PluginError::config(format!(
                "http listener `{name}` claimed a reserved path: /healthz, /readyz, and /metrics are reserved by kxed"
            )));
        }
        let mut guard = self.inner.lock();
        if guard.sealed {
            return Err(PluginError::message(
                "extra HTTP listeners were already sealed; register them in Plugin::start",
            ));
        }
        if guard.entries.iter().any(|entry| entry.name == name) {
            return Err(PluginError::config(format!(
                "extra HTTP listener `{name}` is registered more than once"
            )));
        }
        guard.entries.push(RegisteredHttpListener { name, service });
        Ok(())
    }

    /// 宿主在全部业务 plugin `start` 完成后调用一次，取走所有独立 HTTP 监听并封存注册表。
    pub fn seal(&self) -> PluginResult<Vec<RegisteredHttpListener>> {
        let mut guard = self.inner.lock();
        if guard.sealed {
            return Err(PluginError::message(
                "extra HTTP listeners were already sealed",
            ));
        }
        guard.sealed = true;
        Ok(std::mem::take(&mut guard.entries))
    }
}

fn is_valid_listener_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

#[cfg(test)]
mod tests {
    use super::{ExtraHttpListeners, HttpListenerService};
    use axum::routing::{get, post};
    use axum::Router;

    #[test]
    fn registers_distinct_listeners_and_rejects_reserved_duplicate_or_sealed() {
        let registry = ExtraHttpListeners::default();
        let rpc = Router::new().route("/rpc", post(|| async { "ok" }));
        registry
            .register(
                "rtp_admin",
                HttpListenerService::new(rpc.clone()).with_loopback_only(true),
            )
            .unwrap();

        let duplicate = registry
            .register("rtp_admin", HttpListenerService::new(rpc.clone()))
            .unwrap_err()
            .to_string();
        assert!(duplicate.contains("more than once"), "{duplicate}");

        let invalid = registry
            .register("Bad-Name", HttpListenerService::new(rpc))
            .unwrap_err()
            .to_string();
        assert!(invalid.contains("[a-z0-9_]"), "{invalid}");

        for path in ["/healthz", "/readyz", "/metrics"] {
            let reserved = Router::new().route(path, get(|| async { "stolen" }));
            let err = registry
                .register("probe_hijack", HttpListenerService::new(reserved))
                .unwrap_err()
                .to_string();
            assert!(err.contains("reserved"), "{path}: {err}");
        }

        let sealed = registry.seal().unwrap();
        assert_eq!(sealed.len(), 1);
        assert_eq!(sealed[0].name, "rtp_admin");
        assert!(sealed[0].service.is_loopback_only());
        assert!(registry.seal().is_err());
        assert!(registry
            .register("after_seal", HttpListenerService::new(Router::new()))
            .is_err());
    }
}
