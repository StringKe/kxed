//! 独立业务/内部 HTTP 监听服务声明与插件注册表：挂到独立端口而非主业务或运维探针路由表。

use super::reserved::claims_reserved_http_path;
use crate::ProcessRole;
use crate::plugin::{PluginError, PluginResult};
use axum::Router;
use parking_lot::Mutex;
use std::net::SocketAddr;
use std::sync::Arc;

/// 独立 HTTP 监听在不同公网开关与进程角色下的绑定策略。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HttpListenerBindPolicy {
    /// 默认策略：仅在进程允许公网连接（`public_enabled = true`）时绑定；
    /// `server.public.enabled = false` 或 `server.role = worker` 时跳过。
    #[default]
    PublicEnabled,
    /// 即使关闭公网连接（`server.public.enabled = false` 或 `server.role = worker`）也绑定；
    /// 必须同时启用 `with_loopback_only(true)` 且最终绑定地址为回环地址。
    AllowWhenPublicDisabled,
    /// 仅在 `server.role = worker` 角色下绑定内部回环监听（不开公网主口），在 `all` 与 `web` 角色下跳过；
    /// 必须保持 `loopback_only = true` 且最终绑定地址为回环地址。
    WorkerOnly,
}

impl HttpListenerBindPolicy {
    /// 允许在无公网模式下绑定的策略必须强制限定回环地址，防止绕过无公网隔离。
    pub const fn requires_loopback(self) -> bool {
        matches!(self, Self::AllowWhenPublicDisabled | Self::WorkerOnly)
    }

    /// 按当前进程的公网开关与运行角色判定该监听是否应当绑定。
    pub const fn is_active(self, public_enabled: bool, role: ProcessRole) -> bool {
        match self {
            Self::PublicEnabled => public_enabled,
            Self::AllowWhenPublicDisabled => true,
            Self::WorkerOnly => matches!(role, ProcessRole::Worker),
        }
    }
}

/// 独立 HTTP 监听的服务声明：携带独立 Axum `Router`、可选代码显式绑定地址、仅限回环约束、可选单独请求体上限与绑定策略。
pub struct HttpListenerService {
    router: Router,
    bind: Option<SocketAddr>,
    loopback_only: bool,
    max_body_bytes: Option<usize>,
    bind_policy: HttpListenerBindPolicy,
}

impl std::fmt::Debug for HttpListenerService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpListenerService")
            .field("bind", &self.bind)
            .field("loopback_only", &self.loopback_only)
            .field("max_body_bytes", &self.max_body_bytes)
            .field("bind_policy", &self.bind_policy)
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
            max_body_bytes: None,
            bind_policy: HttpListenerBindPolicy::PublicEnabled,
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

    /// 为当前独立 HTTP 监听单独指定单次请求体字节上限，优先级高于 `server.http.listeners.<name>.max_body_bytes`；
    /// 未设置时沿用全局 `server.http.max_body_bytes`。必须大于 0。
    #[must_use]
    pub fn with_max_body_bytes(mut self, max_body_bytes: usize) -> Self {
        self.max_body_bytes = Some(max_body_bytes);
        self
    }

    /// 设置独立 HTTP 监听在不同公网开关与进程角色下的绑定策略。
    #[must_use]
    pub fn with_bind_policy(mut self, policy: HttpListenerBindPolicy) -> Self {
        self.bind_policy = policy;
        self
    }

    /// 开关在 `public_enabled = false`（如 `server.public.enabled = false` 或 `server.role = worker`）时是否仍绑定该监听。
    /// 设为 `true` 时须配合 `with_loopback_only(true)` 且绑定回环地址，否则在注册或启动校验时拒绝。
    #[must_use]
    pub fn with_allow_when_public_disabled(mut self, allow: bool) -> Self {
        if allow {
            self.bind_policy = HttpListenerBindPolicy::AllowWhenPublicDisabled;
        } else if self.bind_policy == HttpListenerBindPolicy::AllowWhenPublicDisabled {
            self.bind_policy = HttpListenerBindPolicy::PublicEnabled;
        }
        self
    }

    /// 显式声明仅在 `server.role = worker` 角色绑定内部回环监听（自动开启 `loopback_only`），
    /// 在 `all` 与 `web` 角色跳过，且不要求开启公网主口。
    #[must_use]
    pub fn with_worker_only(mut self) -> Self {
        self.loopback_only = true;
        self.bind_policy = HttpListenerBindPolicy::WorkerOnly;
        self
    }

    pub fn bind_addr(&self) -> Option<SocketAddr> {
        self.bind
    }

    pub fn is_loopback_only(&self) -> bool {
        self.loopback_only
    }

    pub fn max_body_bytes(&self) -> Option<usize> {
        self.max_body_bytes
    }

    pub fn bind_policy(&self) -> HttpListenerBindPolicy {
        self.bind_policy
    }

    pub fn router(&self) -> &Router {
        &self.router
    }

    pub fn into_router(self) -> Router {
        self.router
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
        if service.max_body_bytes == Some(0) {
            return Err(PluginError::config(format!(
                "http listener `{name}` max_body_bytes must be greater than 0"
            )));
        }
        if service.bind_policy.requires_loopback() && !service.loopback_only {
            return Err(PluginError::config(format!(
                "http listener `{name}` allows binding without public connections or as worker_only, so it must set with_loopback_only(true)"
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
    use super::{ExtraHttpListeners, HttpListenerBindPolicy, HttpListenerService};
    use crate::ProcessRole;
    use axum::Router;
    use axum::routing::{get, post};

    #[test]
    fn registers_distinct_listeners_and_rejects_reserved_duplicate_or_sealed() {
        let registry = ExtraHttpListeners::default();
        let rpc = Router::new().route("/rpc", post(|| async { "ok" }));
        registry
            .register(
                "rtp_admin",
                HttpListenerService::new(rpc.clone())
                    .with_loopback_only(true)
                    .with_max_body_bytes(2 * 1024 * 1024),
            )
            .unwrap();

        let duplicate = registry
            .register("rtp_admin", HttpListenerService::new(rpc.clone()))
            .unwrap_err()
            .to_string();
        assert!(duplicate.contains("more than once"), "{duplicate}");

        let invalid = registry
            .register("Bad-Name", HttpListenerService::new(rpc.clone()))
            .unwrap_err()
            .to_string();
        assert!(invalid.contains("[a-z0-9_]"), "{invalid}");

        let zero_limit = registry
            .register(
                "zero_limit",
                HttpListenerService::new(rpc.clone()).with_max_body_bytes(0),
            )
            .unwrap_err()
            .to_string();
        assert!(zero_limit.contains("max_body_bytes"), "{zero_limit}");

        let missing_loopback = registry
            .register(
                "unsafe_public_off",
                HttpListenerService::new(rpc.clone()).with_allow_when_public_disabled(true),
            )
            .unwrap_err()
            .to_string();
        assert!(
            missing_loopback.contains("with_loopback_only(true)"),
            "{missing_loopback}"
        );

        registry
            .register(
                "worker_rpc",
                HttpListenerService::new(rpc).with_worker_only(),
            )
            .unwrap();

        for path in ["/healthz", "/readyz", "/metrics"] {
            let reserved = Router::new().route(path, get(|| async { "stolen" }));
            let err = registry
                .register("probe_hijack", HttpListenerService::new(reserved))
                .unwrap_err()
                .to_string();
            assert!(err.contains("reserved"), "{path}: {err}");
        }

        let sealed = registry.seal().unwrap();
        assert_eq!(sealed.len(), 2);
        assert_eq!(sealed[0].name, "rtp_admin");
        assert!(sealed[0].service.is_loopback_only());
        assert_eq!(sealed[0].service.max_body_bytes(), Some(2 * 1024 * 1024));
        assert_eq!(
            sealed[0].service.bind_policy(),
            HttpListenerBindPolicy::PublicEnabled
        );
        assert_eq!(sealed[1].name, "worker_rpc");
        assert!(sealed[1].service.is_loopback_only());
        assert_eq!(
            sealed[1].service.bind_policy(),
            HttpListenerBindPolicy::WorkerOnly
        );
        assert!(registry.seal().is_err());
        assert!(
            registry
                .register("after_seal", HttpListenerService::new(Router::new()))
                .is_err()
        );
    }

    #[test]
    fn bind_policy_activation_matrix_matches_public_flag_and_role() {
        assert!(HttpListenerBindPolicy::PublicEnabled.is_active(true, ProcessRole::All));
        assert!(HttpListenerBindPolicy::PublicEnabled.is_active(true, ProcessRole::Web));
        assert!(!HttpListenerBindPolicy::PublicEnabled.is_active(false, ProcessRole::All));
        assert!(!HttpListenerBindPolicy::PublicEnabled.is_active(false, ProcessRole::Worker));

        assert!(HttpListenerBindPolicy::AllowWhenPublicDisabled.is_active(true, ProcessRole::All));
        assert!(HttpListenerBindPolicy::AllowWhenPublicDisabled.is_active(false, ProcessRole::All));
        assert!(
            HttpListenerBindPolicy::AllowWhenPublicDisabled.is_active(false, ProcessRole::Worker)
        );

        assert!(!HttpListenerBindPolicy::WorkerOnly.is_active(true, ProcessRole::All));
        assert!(!HttpListenerBindPolicy::WorkerOnly.is_active(true, ProcessRole::Web));
        assert!(!HttpListenerBindPolicy::WorkerOnly.is_active(false, ProcessRole::All));
        assert!(HttpListenerBindPolicy::WorkerOnly.is_active(false, ProcessRole::Worker));
    }
}
