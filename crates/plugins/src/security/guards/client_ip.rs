//! `forwarded_headers` 策略下的客户端地址与请求协议解析，确保限流键与业务提取的 `ClientIp` 读取同一次判定结果。

use super::{forwarded, Guard};
use crate::security::{SecurityMetrics, TrustedProxyConfig};
use axum::extract::{ConnectInfo, Request};
use axum::http::{HeaderMap, HeaderName};
use axum::response::Response;
use ipnet::IpNet;
use kxed_core::{forwarded_client, forwarded_client_through, ClientIp, RequestScheme};
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct ForwardedClient {
    proxies: Arc<[IpNet]>,
    client_ip_header: Option<HeaderName>,
}

enum CustomHeaderIp {
    Missing,
    Valid(IpAddr),
    Invalid,
}

impl ForwardedClient {
    pub(crate) fn new(config: &TrustedProxyConfig) -> Self {
        let proxies = config
            .networks()
            .expect("validated trusted_proxy.cidrs parse");
        Self {
            proxies: proxies.into(),
            client_ip_header: config.client_ip_header_name(),
        }
    }

    /// 未配置 `cidrs` 时将连接对端视作唯一代理；配置 `cidrs` 时对端不在网段内直接取对端地址。
    /// 对端可信且配置了 `client_ip_header` 时优先读取该头中的单个合法 IP；头缺失时再回退标准转发头。
    pub(crate) fn resolve<T>(&self, request: &axum::http::Request<T>) -> Option<IpAddr> {
        let headers = request.headers();
        if self.proxies.is_empty() {
            if let Some(header) = &self.client_ip_header {
                match resolve_custom_header(headers, header) {
                    CustomHeaderIp::Valid(ip) => return Some(ip),
                    CustomHeaderIp::Invalid => return None,
                    CustomHeaderIp::Missing => {}
                }
            }
            return forwarded_client(headers);
        }
        let ConnectInfo(peer) = request.extensions().get::<ConnectInfo<SocketAddr>>()?;
        if !self.trusts(peer.ip()) {
            return Some(peer.ip());
        }
        if let Some(header) = &self.client_ip_header {
            match resolve_custom_header(headers, header) {
                CustomHeaderIp::Valid(ip) => return Some(ip),
                CustomHeaderIp::Invalid => return None,
                CustomHeaderIp::Missing => {}
            }
        }
        forwarded_client_through(headers, |address| self.trusts(address))
    }

    pub(crate) fn carries_client_ip_header(&self, headers: &HeaderMap) -> bool {
        self.client_ip_header
            .as_ref()
            .is_some_and(|header| headers.contains_key(header))
    }

    pub(crate) fn trusts_peer<T>(&self, request: &axum::http::Request<T>) -> bool {
        self.proxies.is_empty()
            || request
                .extensions()
                .get::<ConnectInfo<SocketAddr>>()
                .is_some_and(|ConnectInfo(peer)| self.trusts(peer.ip()))
    }

    /// 连接对端可信且携带 `X-Forwarded-Proto` 时采用其协议声明，否则回退至监听器 TLS 扩展。
    pub(crate) fn scheme<T>(&self, request: &axum::http::Request<T>) -> RequestScheme {
        if self.trusts_peer(request) {
            if let Some(proto) = forwarded::forwarded_proto(request.headers()) {
                return if proto.eq_ignore_ascii_case("https") {
                    RequestScheme::Https
                } else {
                    RequestScheme::Http
                };
            }
        }
        RequestScheme::from_extensions(request.extensions())
    }

    fn ignores_peer<T>(&self, request: &axum::http::Request<T>) -> bool {
        let peer = request.extensions().get::<ConnectInfo<SocketAddr>>();
        !self.proxies.is_empty() && peer.is_some_and(|ConnectInfo(peer)| !self.trusts(peer.ip()))
    }

    fn trusts(&self, address: IpAddr) -> bool {
        let address = address.to_canonical();
        self.proxies
            .iter()
            .any(|network| network.contains(&address))
    }
}

pub(crate) struct AttachClient {
    pub(crate) client: ForwardedClient,
    pub(crate) metrics: SecurityMetrics,
}

impl Guard for AttachClient {
    type Ctx = ();

    fn enter(&self, request: &mut Request) -> Result<(), Box<Response>> {
        let client = &self.client;
        if client.ignores_peer(request)
            && (forwarded::carries_forwarded(request.headers())
                || client.carries_client_ip_header(request.headers()))
        {
            forwarded::record_untrusted_peer(&self.metrics);
        }
        if let Some(address) = client.resolve(request) {
            request
                .extensions_mut()
                .insert(ClientIp(address.to_canonical()));
        }
        let scheme = client.scheme(request);
        request.extensions_mut().insert(scheme);
        Ok(())
    }
}

fn resolve_custom_header(headers: &HeaderMap, name: &HeaderName) -> CustomHeaderIp {
    let mut values = headers.get_all(name).iter();
    match (values.next(), values.next()) {
        (None, _) => CustomHeaderIp::Missing,
        (Some(value), None) => value
            .to_str()
            .ok()
            .and_then(|raw| parse_single_ip(raw.trim()))
            .map_or(CustomHeaderIp::Invalid, CustomHeaderIp::Valid),
        (Some(_), Some(_)) => CustomHeaderIp::Invalid,
    }
}

fn parse_single_ip(raw: &str) -> Option<IpAddr> {
    if let Ok(ip) = raw.parse::<IpAddr>() {
        return Some(ip);
    }
    raw.strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .and_then(|inner| inner.parse::<Ipv6Addr>().ok())
        .map(IpAddr::V6)
}
