use crate::PluginResult;
use std::net::SocketAddr;

/// 绑定之前按配置地址判定；`0.0.0.0` 与 `[::]` 这类通配地址按非回环处理。
pub(super) struct ExposurePolicy {
    pub(super) http: Option<SocketAddr>,
    pub(super) websocket: Option<SocketAddr>,
    pub(super) management_configured: bool,
    pub(super) security_registered: bool,
    pub(super) allow_without_security: bool,
    pub(super) public_enabled: bool,
    /// SecurityPlugin 的 `security.trusted_proxy.policy` 仍是默认 `unset`。
    pub(super) trusted_proxy_unset: bool,
}

/// 默认 assembly 不带 SecurityPlugin：业务端口离开 loopback 时没有安全头、限流与 CORS，
/// 没有 management 端口时 `/metrics`、`/readyz` 也在业务端口上无认证公开，两者都在启动期拒绝。
/// 公网端口前是否有反向代理决定限流 key 取对端还是转发头，未声明时全站可能落进同一个桶，同样拒绝。
pub(super) fn check_exposure(policy: &ExposurePolicy) -> PluginResult {
    let Some(bind) = exposed_bind(policy) else {
        return Ok(());
    };
    if !policy.security_registered && !policy.allow_without_security {
        return Err(format!(
            "server.http.bind {bind} is reachable beyond loopback without SecurityPlugin; register SecurityPlugin (facade feature security) or set server.http.allow_without_security = true"
        )
        .into());
    }
    if !policy.management_configured {
        return Err("server.management.bind is required when server.http.bind is not loopback; /metrics, /healthz and /readyz are only served on the management listener".into());
    }
    if policy.security_registered && policy.trusted_proxy_unset {
        return Err(format!(
            "server.http.bind {bind} is reachable beyond loopback while security.trusted_proxy.policy is unset; set it to \"peer\" when clients connect directly, or \"forwarded_headers\" when a trusted reverse proxy sits in front and sets X-Forwarded-For"
        )
        .into());
    }
    Ok(())
}

/// 启动期按暴露情形留一条日志：缺 SecurityPlugin 而由承认键放行的公网绑定写 warn；
/// 回环绑定是开发、示例与 benchmark 的常态，缺 SecurityPlugin 时写 info；带 SecurityPlugin 却没声明
/// `trusted_proxy.policy` 时同机反向代理会让全部客户端落进代理 IP 的同一个限流桶，写 warn。
pub(super) fn log_exposure(policy: &ExposurePolicy) {
    match exposure_notice(policy) {
        Some(ExposureNotice::Acknowledged(bind)) => tracing::warn!(
            target: "kxed::runtime",
            category = "security",
            %bind,
            "HTTP listener is reachable beyond loopback without SecurityPlugin (server.http.allow_without_security = true): no CSRF check, CORS policy, security headers or rate limit; only server.http.max_body_bytes bounds request bodies"
        ),
        Some(ExposureNotice::Loopback(bind)) => tracing::info!(
            target: "kxed::runtime",
            category = "security",
            %bind,
            "HTTP listener is bound to loopback without SecurityPlugin: no CSRF check, CORS policy, security headers or rate limit in this process; if a reverse proxy on this host serves it publicly, register SecurityPlugin (facade feature security)"
        ),
        Some(ExposureNotice::TrustedProxyUnset(bind)) => tracing::warn!(
            target: "kxed::runtime",
            category = "security",
            %bind,
            "HTTP listener is bound to loopback while security.trusted_proxy.policy is unset: if a reverse proxy on this host serves it, every client shares the proxy IP and one rate-limit bucket; set it to \"forwarded_headers\" when that proxy sets X-Forwarded-For, or \"peer\" when clients connect directly"
        ),
        None => {}
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ExposureNotice {
    Acknowledged(SocketAddr),
    Loopback(SocketAddr),
    TrustedProxyUnset(SocketAddr),
}

fn exposure_notice(policy: &ExposurePolicy) -> Option<ExposureNotice> {
    if !policy.public_enabled {
        return None;
    }
    let exposed = exposed_bind(policy);
    let loopback = policy.http.or(policy.websocket);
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

/// `PUBLIC_CONNECTIONS` 关闭的进程只有运维 HTTP 面，不受这两条规则约束。
fn exposed_bind(policy: &ExposurePolicy) -> Option<SocketAddr> {
    if !policy.public_enabled {
        return None;
    }
    policy
        .http
        .into_iter()
        .chain(policy.websocket)
        .find(|addr| !addr.ip().is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(http: &str, management: bool, security: bool, allow: bool) -> ExposurePolicy {
        ExposurePolicy {
            http: Some(http.parse().unwrap()),
            websocket: None,
            management_configured: management,
            security_registered: security,
            allow_without_security: allow,
            public_enabled: true,
            trusted_proxy_unset: false,
        }
    }

    #[test]
    fn a_public_bind_with_an_unset_trusted_proxy_policy_is_rejected() {
        let mut unset = policy("0.0.0.0:8080", true, true, false);
        unset.trusted_proxy_unset = true;
        let error = rejection(&unset).unwrap();
        for expected in [
            "security.trusted_proxy.policy",
            "\"peer\"",
            "\"forwarded_headers\"",
        ] {
            assert!(error.contains(expected), "{error}");
        }
        let mut loopback = policy("127.0.0.1:8080", false, true, false);
        loopback.trusted_proxy_unset = true;
        assert_eq!(rejection(&loopback), None);
        unset.trusted_proxy_unset = false;
        assert_eq!(rejection(&unset), None);
    }

    fn rejection(policy: &ExposurePolicy) -> Option<String> {
        check_exposure(policy).err().map(|error| error.to_string())
    }

    #[test]
    fn loopback_binds_need_neither_security_nor_management() {
        assert_eq!(
            rejection(&policy("127.0.0.1:8080", false, false, false)),
            None
        );
        assert_eq!(rejection(&policy("[::1]:8080", false, false, false)), None);
    }

    #[test]
    fn a_public_bind_without_security_is_rejected_unless_acknowledged() {
        for bind in ["0.0.0.0:8080", "[::]:8080", "10.0.0.5:8080"] {
            let error = rejection(&policy(bind, true, false, false)).unwrap();
            assert!(error.contains("allow_without_security"), "{error}");
            assert_eq!(rejection(&policy(bind, true, false, true)), None);
        }
    }

    #[test]
    fn the_acknowledgement_does_not_waive_the_management_listener() {
        let error = rejection(&policy("0.0.0.0:8080", false, false, true)).unwrap();
        assert!(
            error.contains("server.management.bind is required"),
            "{error}"
        );
        let error = rejection(&policy("0.0.0.0:8080", false, true, false)).unwrap();
        assert!(
            error.contains("server.management.bind is required"),
            "{error}"
        );
        assert_eq!(rejection(&policy("0.0.0.0:8080", true, true, false)), None);
    }

    #[test]
    fn a_public_websocket_listener_counts_as_exposure() {
        let mut exposed = policy("127.0.0.1:8080", false, false, false);
        exposed.websocket = Some("0.0.0.0:8081".parse().unwrap());
        assert!(rejection(&exposed).is_some());
    }

    #[test]
    fn listeners_are_classified_for_the_startup_notice() {
        let loopback = policy("127.0.0.1:8080", false, false, false);
        assert_eq!(
            exposure_notice(&loopback),
            Some(ExposureNotice::Loopback("127.0.0.1:8080".parse().unwrap()))
        );
        let acknowledged = policy("0.0.0.0:8080", true, false, true);
        assert_eq!(
            exposure_notice(&acknowledged),
            Some(ExposureNotice::Acknowledged(
                "0.0.0.0:8080".parse().unwrap()
            ))
        );
        assert_eq!(
            exposure_notice(&policy("127.0.0.1:8080", false, true, false)),
            None
        );
        let mut background = loopback;
        background.public_enabled = false;
        assert_eq!(exposure_notice(&background), None);
    }

    #[test]
    fn a_loopback_bind_with_security_and_an_unset_trusted_proxy_policy_is_flagged() {
        let mut unset = policy("127.0.0.1:8080", false, true, false);
        unset.trusted_proxy_unset = true;
        assert_eq!(
            exposure_notice(&unset),
            Some(ExposureNotice::TrustedProxyUnset(
                "127.0.0.1:8080".parse().unwrap()
            ))
        );
        let mut public = policy("0.0.0.0:8080", true, true, false);
        public.trusted_proxy_unset = true;
        assert_eq!(exposure_notice(&public), None);
        unset.public_enabled = false;
        assert_eq!(exposure_notice(&unset), None);
    }

    #[test]
    fn processes_without_public_connections_are_exempt() {
        let mut background = policy("0.0.0.0:8080", false, false, false);
        background.public_enabled = false;
        assert_eq!(rejection(&background), None);
    }
}
