use super::TransportState;
use std::net::SocketAddr;

/// 默认 assembly 不带 SecurityPlugin：绑定到 loopback 之外时没有 CORS、安全头、限流与请求体上限，
/// 没有 management 端口时 `/metrics`、`/readyz` 也在业务端口上无认证公开。启动期各写一条 warn。
pub(super) fn warn_exposed(
    addresses: &TransportState,
    public_enabled: bool,
    security_registered: bool,
) {
    if !public_enabled {
        return;
    }
    let exposed = std::iter::once(addresses.http)
        .chain(addresses.ws)
        .find(|addr| !addr.ip().is_loopback());
    let Some(bind) = exposed else {
        return;
    };
    if !security_registered {
        warn_without_security(bind);
    }
    if addresses.management.is_none() {
        warn_public_operations(bind);
    }
}

fn warn_without_security(bind: SocketAddr) {
    tracing::warn!(
        target: "kxed::runtime",
        category = "security",
        %bind,
        "HTTP listener is reachable beyond loopback without SecurityPlugin: no CORS policy, security headers, rate limit or request body limit"
    );
}

fn warn_public_operations(bind: SocketAddr) {
    tracing::warn!(
        target: "kxed::runtime",
        category = "security",
        %bind,
        "server.management.bind is not set: /metrics and /readyz are served without authentication on the business HTTP listener"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::test_support::EventCount;
    use std::sync::atomic::Ordering;

    fn state(http: &str, management: Option<&str>) -> TransportState {
        TransportState {
            http: http.parse().unwrap(),
            ws: None,
            tcp: None,
            udp: None,
            management: management.map(|addr| addr.parse().unwrap()),
        }
    }

    fn warnings(addresses: &TransportState, security_registered: bool) -> usize {
        let (subscriber, warnings) = EventCount::at(tracing::Level::WARN);
        let _subscriber = tracing::subscriber::set_default(subscriber);
        kxed_core::testing::pin_callsite_interest();
        warn_exposed(addresses, true, security_registered);
        warnings.load(Ordering::SeqCst)
    }

    #[test]
    fn a_public_bind_without_security_or_management_warns_twice() {
        assert_eq!(warnings(&state("0.0.0.0:8080", None), false), 2);
    }

    #[test]
    fn loopback_binds_do_not_warn() {
        assert_eq!(warnings(&state("127.0.0.1:8080", None), false), 0);
        assert_eq!(warnings(&state("[::1]:8080", None), false), 0);
    }

    #[test]
    fn security_and_a_management_port_silence_both_warnings() {
        let addresses = state("0.0.0.0:8080", Some("127.0.0.1:9090"));
        assert_eq!(warnings(&addresses, true), 0);
    }
}
