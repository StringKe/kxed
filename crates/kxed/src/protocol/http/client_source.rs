//! host 准入层与维护 stage 的来源地址。
//! 两者在 Security 外侧，请求里还没有 SecurityPlugin 写入的 `ClientIp`，这里按它生效的 `security.trusted_proxy` 同一规则还原一次，按来源计数与 handler 读到的来源一致。

use crate::plugin::AppState;
use axum::extract::{ConnectInfo, Request};
use axum::http::HeaderName;
use kxed_utils::net::CidrSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
pub(super) struct Sources {
    /// `forwarded_headers` 策略下的可信代理配置。`None` 时按连接对端计。
    forwarded: Option<TrustedProxySources>,
}

#[derive(Clone, Debug)]
struct TrustedProxySources {
    proxies: Arc<CidrSet>,
    client_ip_header: Option<HeaderName>,
}

impl Sources {
    /// 只读 SecurityPlugin 发布的生效配置：没装它时 `ClientIp` 就是连接对端，转发头不可信。
    #[cfg(feature = "security")]
    pub(super) fn new(state: &AppState) -> Self {
        use crate::plugins::security::{SecurityConfig, TrustedProxyPolicy};
        let forwarded = state.get::<SecurityConfig>().and_then(|config| {
            let proxies = &config.trusted_proxy;
            if proxies.policy != TrustedProxyPolicy::ForwardedHeaders {
                return None;
            }
            let cidrs = proxies.cidr_set().ok()?;
            Some(TrustedProxySources {
                proxies: Arc::new(cidrs),
                client_ip_header: proxies.client_ip_header_name(),
            })
        });
        Self { forwarded }
    }

    #[cfg(not(feature = "security"))]
    pub(super) fn new(_state: &AppState) -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub(super) fn forwarded_through(proxies: Vec<ipnet::IpNet>) -> Self {
        Self {
            forwarded: Some(TrustedProxySources {
                proxies: Arc::new(CidrSet::from_networks(proxies)),
                client_ip_header: None,
            }),
        }
    }

    #[cfg(test)]
    pub(super) fn forwarded_with_header(
        proxies: Vec<ipnet::IpNet>,
        client_ip_header: HeaderName,
    ) -> Self {
        Self {
            forwarded: Some(TrustedProxySources {
                proxies: Arc::new(CidrSet::from_networks(proxies)),
                client_ip_header: Some(client_ip_header),
            }),
        }
    }

    /// 与 `ClientIp` 同一结论：复用 `kxed_core::resolve_forwarded_client`，取不到时回落到连接对端，没有连接信息时为 `None`。
    pub(super) fn of(&self, request: &Request) -> Option<IpAddr> {
        let peer = request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(peer)| peer.ip());
        let Some(forwarded) = &self.forwarded else {
            return peer.map(|ip| ip.to_canonical());
        };
        let resolved = kxed_core::resolve_forwarded_client(
            request.headers(),
            peer,
            !forwarded.proxies.is_empty(),
            |address| forwarded.proxies.contains(address),
            forwarded.client_ip_header.as_ref(),
        );
        resolved.or(peer).map(|ip| ip.to_canonical())
    }
}

#[cfg(test)]
mod tests {
    use super::Sources;
    use axum::body::Body;
    use axum::extract::{ConnectInfo, Request};
    use axum::http::HeaderName;
    use std::net::{IpAddr, SocketAddr};

    #[test]
    fn sources_respects_custom_client_ip_header_for_trusted_cdn() {
        let sources = Sources::forwarded_with_header(
            vec!["10.0.0.0/8".parse().unwrap()],
            HeaderName::from_static("cf-connecting-ip"),
        );
        let mut req = Request::builder()
            .uri("/hello")
            .header("cf-connecting-ip", "203.0.113.55")
            .header("x-forwarded-for", "198.51.100.1")
            .body(Body::empty())
            .unwrap();
        req.extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([10, 0, 0, 5], 12345))));
        assert_eq!(
            sources.of(&req),
            Some("203.0.113.55".parse::<IpAddr>().unwrap())
        );

        let mut untrusted = Request::builder()
            .uri("/hello")
            .header("cf-connecting-ip", "203.0.113.55")
            .body(Body::empty())
            .unwrap();
        untrusted
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([198, 51, 100, 9], 12345))));
        assert_eq!(
            sources.of(&untrusted),
            Some("198.51.100.9".parse::<IpAddr>().unwrap())
        );
    }

    #[test]
    fn sources_skips_cloudfront_and_vpc_hops_and_ignores_spoofed_left_entries() {
        let mut cidrs: Vec<ipnet::IpNet> = (0..200_u16)
            .map(|idx| format!("15.158.{idx}.0/24").parse().unwrap())
            .collect();
        cidrs.push("10.61.0.0/16".parse().unwrap());
        let sources = Sources::forwarded_through(cidrs);

        let mut req = Request::builder()
            .uri("/hello")
            .header("x-forwarded-for", "10.61.9.9, 203.0.113.50, 15.158.199.10")
            .body(Body::empty())
            .unwrap();
        req.extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([10, 61, 1, 20], 44321))));
        assert_eq!(
            sources.of(&req),
            Some("203.0.113.50".parse::<IpAddr>().unwrap())
        );

        let mut direct = Request::builder()
            .uri("/hello")
            .header("x-forwarded-for", "203.0.113.50, 15.158.199.10")
            .body(Body::empty())
            .unwrap();
        direct
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([198, 51, 100, 77], 55555))));
        assert_eq!(
            sources.of(&direct),
            Some("198.51.100.77".parse::<IpAddr>().unwrap())
        );
    }
}
