//! `forwarded_headers` 策略下的客户端地址与请求协议解析，确保限流键与业务提取的 `ClientIp` 读取同一次判定结果。

use super::{forwarded, Guard};
use crate::security::{SecurityMetrics, TrustedProxyConfig};
use axum::extract::{ConnectInfo, Request};
use axum::response::Response;
use ipnet::IpNet;
use kxed_core::{forwarded_client, forwarded_client_through, ClientIp, RequestScheme};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct ForwardedClient {
    proxies: Arc<[IpNet]>,
}

impl ForwardedClient {
    pub(crate) fn new(config: &TrustedProxyConfig) -> Self {
        let proxies = config
            .networks()
            .expect("validated trusted_proxy.cidrs parse");
        Self {
            proxies: proxies.into(),
        }
    }

    /// 未配置 `cidrs` 时将连接对端视作唯一代理取最右转发地址；配置 `cidrs` 时对端不在网段内直接取对端地址，在网段内则自右向左跳过可信代理。
    pub(crate) fn resolve<T>(&self, request: &axum::http::Request<T>) -> Option<IpAddr> {
        let headers = request.headers();
        if self.proxies.is_empty() {
            return forwarded_client(headers);
        }
        let ConnectInfo(peer) = request.extensions().get::<ConnectInfo<SocketAddr>>()?;
        if !self.trusts(peer.ip()) {
            return Some(peer.ip());
        }
        forwarded_client_through(headers, |address| self.trusts(address))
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
        if client.ignores_peer(request) && forwarded::carries_forwarded(request.headers()) {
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
