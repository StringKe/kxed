use crate::plugin::{PluginError, PluginResult};
use std::net::{IpAddr, SocketAddr};

/// 绑定之前按配置地址判定；`0.0.0.0` 与 `[::]` 这类通配地址按非回环处理。
pub(super) struct ExposurePolicy {
    pub(super) http: Option<SocketAddr>,
    pub(super) websocket: Option<SocketAddr>,
    pub(super) management: Option<SocketAddr>,
    pub(super) security_registered: bool,
    pub(super) allow_without_security: bool,
    pub(super) public_enabled: bool,
    /// SecurityPlugin 的 `security.trusted_proxy.policy` 仍是默认 `unset`。
    pub(super) trusted_proxy_unset: bool,
    /// 未设 `KXED_ENV` 却读到了环境 overlay 时的环境名。
    pub(super) implicit_environment: Option<String>,
    /// `!cfg!(debug_assertions)`，由构造处填入，单测据此覆盖两种构建。
    pub(super) release_build: bool,
}

/// 默认 assembly 不带 SecurityPlugin：业务端口离开 loopback 时缺它、缺 management 端口或缺 `trusted_proxy.policy` 都在启动期拒绝，缺的几项合成一条错误一次列全。
/// local overlay 常带 `secure = false` 与 `policy = "peer"`，漏设 `KXED_ENV` 会让上面几条静默放行；回环绑定也可能由同机反向代理对外，
/// 所以 release 构建的公开连接进程读到缺省环境的 overlay 一律拒绝，`cargo run` 的 debug 构建只在离开回环时拒绝。
pub(super) fn check_exposure(policy: &ExposurePolicy) -> PluginResult {
    let exposed = exposed_bind(policy);
    let mut missing = Vec::new();
    if let Some(Listener { key, addr }) = exposed {
        if !policy.security_registered && !policy.allow_without_security {
            missing.push(format!(
                "{key} {addr} is reachable beyond loopback without SecurityPlugin; register SecurityPlugin (facade feature security) or set server.http.allow_without_security = true"
            ));
        }
        if policy.management.is_none() {
            missing.push(format!(
                "server.management.bind is required when {key} is not loopback; /metrics, /healthz and /readyz are only served on the management listener"
            ));
        }
        if policy.security_registered && policy.trusted_proxy_unset {
            missing.push(format!(
                "{key} {addr} is reachable beyond loopback while security.trusted_proxy.policy is unset; set it to \"peer\" when clients connect directly, or \"forwarded_headers\" when a trusted reverse proxy sits in front and sets X-Forwarded-For"
            ));
        }
    }
    if let Some(environment) = &policy.implicit_environment {
        match exposed {
            Some(Listener { key, addr }) => missing.push(format!(
                "{key} {addr} is reachable beyond loopback while KXED_ENV is unset, so the default environment \"{environment}\" and its overlay were loaded; set KXED_ENV to the deployment environment, for example production"
            )),
            None if policy.public_enabled && policy.release_build => missing.push(format!(
                "this release build serves public connections while KXED_ENV is unset, so the default environment \"{environment}\" and its overlay were loaded; a reverse proxy on this host may serve the loopback listener publicly, so a release build must set KXED_ENV to the deployment environment, for example production"
            )),
            None => {}
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(PluginError::config(missing.join("; also ")))
    }
}

/// 配置键与地址一起报告，运维按键名找到实际离开回环的 listener。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Listener {
    key: &'static str,
    addr: SocketAddr,
}

impl Listener {
    fn http(addr: SocketAddr) -> Self {
        Self {
            key: "server.http.bind",
            addr,
        }
    }

    fn websocket(addr: SocketAddr) -> Self {
        Self {
            key: "server.websocket.bind",
            addr,
        }
    }
}

/// 启动期按暴露情形留一条日志：缺 SecurityPlugin 而由承认键放行的公网绑定写 warn；
/// 回环绑定是开发、示例与 benchmark 的常态，缺 SecurityPlugin 时写 info；带 SecurityPlugin 却没声明
/// `trusted_proxy.policy` 时同机反向代理会让全部客户端落进代理 IP 的同一个限流桶，写 warn。
pub(super) fn log_exposure(policy: &ExposurePolicy) {
    match exposure_notice(policy) {
        Some(ExposureNotice::Acknowledged(Listener { key, addr: bind })) => tracing::warn!(
            target: "kxed::runtime",
            category = "security",
            key,
            %bind,
            "{key} {bind} is reachable beyond loopback without SecurityPlugin (server.http.allow_without_security = true): no CSRF check, WebSocket Origin check, CORS policy, security headers or rate limit; only server.http.max_body_bytes bounds request bodies"
        ),
        Some(ExposureNotice::Loopback(Listener { key, addr: bind })) => tracing::info!(
            target: "kxed::runtime",
            category = "security",
            key,
            %bind,
            "HTTP listener is bound to loopback without SecurityPlugin: no CSRF check, WebSocket Origin check, CORS policy, security headers or rate limit in this process; if a reverse proxy on this host serves it publicly, register SecurityPlugin (facade feature security)"
        ),
        Some(ExposureNotice::TrustedProxyUnset(Listener { key, addr: bind })) => tracing::warn!(
            target: "kxed::runtime",
            category = "security",
            key,
            %bind,
            "HTTP listener is bound to loopback while security.trusted_proxy.policy is unset: if a reverse proxy on this host serves it, every client shares the proxy IP and one rate-limit bucket; set it to \"forwarded_headers\" when that proxy sets X-Forwarded-For, or \"peer\" when clients connect directly"
        ),
        Some(ExposureNotice::Background(Listener { key, addr: bind })) => tracing::warn!(
            target: "kxed::runtime",
            category = "security",
            key,
            %bind,
            "this process has server.public.enabled = false but its HTTP listener is bound to a wildcard or public address: /metrics, /healthz and /readyz are served there without authentication; bind it to loopback or a private network address, or probe server.management.bind instead"
        ),
        None => {}
    }
    if let Some(bind) = public_management(policy) {
        tracing::warn!(
            target: "kxed::runtime",
            category = "security",
            key = "server.management.bind",
            %bind,
            "server.management.bind {bind} is a public address: /metrics, /healthz and /readyz are served there without authentication, and /metrics exposes route, queue and guard labels; bind it to loopback or a private network address"
        );
    }
}

/// 容器里 management 惯常绑通配地址、由编排只在集群内暴露，只对明确的公网地址提示。
fn public_management(policy: &ExposurePolicy) -> Option<SocketAddr> {
    policy.management.filter(|addr| {
        !addr.ip().to_canonical().is_unspecified() && !loopback_or_private(addr.ip())
    })
}

#[derive(Debug, PartialEq, Eq)]
enum ExposureNotice {
    Acknowledged(Listener),
    Loopback(Listener),
    TrustedProxyUnset(Listener),
    Background(Listener),
}

fn listeners(policy: &ExposurePolicy) -> impl Iterator<Item = Listener> {
    policy
        .http
        .map(Listener::http)
        .into_iter()
        .chain(policy.websocket.map(Listener::websocket))
}

/// 后台进程不绑定 WebSocket 端口，HTTP 面不做启动拒绝，绑到通配或公网地址时只写 warn。
fn exposure_notice(policy: &ExposurePolicy) -> Option<ExposureNotice> {
    if !policy.public_enabled {
        return policy
            .http
            .filter(|addr| !loopback_or_private(addr.ip()))
            .map(|addr| ExposureNotice::Background(Listener::http(addr)));
    }
    let exposed = exposed_bind(policy);
    let loopback = listeners(policy).next();
    if policy.security_registered {
        return loopback
            .filter(|_| policy.trusted_proxy_unset && exposed.is_none())
            .map(ExposureNotice::TrustedProxyUnset);
    }
    match exposed {
        Some(bind) => policy
            .allow_without_security
            .then_some(ExposureNotice::Acknowledged(bind)),
        None => loopback.map(ExposureNotice::Loopback),
    }
}

fn loopback_or_private(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    }
}

/// `PUBLIC_CONNECTIONS` 关闭的进程只有运维 HTTP 面，不受这两条规则约束。
fn exposed_bind(policy: &ExposurePolicy) -> Option<Listener> {
    if !policy.public_enabled {
        return None;
    }
    listeners(policy).find(|listener| !listener.addr.ip().to_canonical().is_loopback())
}

#[cfg(test)]
mod tests;
