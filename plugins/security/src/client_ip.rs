//! `forwarded_headers` 策略下的客户端地址。限流 key 与 handler 读到的 `ClientIp` 出自同一次判定，
//! 两者不会对同一个请求给出不同的来源。

use crate::{forwarded, SecurityMetrics, TrustedProxyConfig};
use axum::extract::{ConnectInfo, Request};
use axum::middleware::Next;
use axum::response::Response;
use ipnet::IpNet;
use kxed_core::{forwarded_client, forwarded_client_through, ClientIp};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct ForwardedClient {
    proxies: Arc<[IpNet]>,
}

impl ForwardedClient {
    /// 只在配置通过 `validate` 后构造。
    pub(crate) fn new(config: &TrustedProxyConfig) -> Self {
        let proxies = config
            .networks()
            .expect("validated trusted_proxy.cidrs parse");
        Self {
            proxies: proxies.into(),
        }
    }

    /// 没有列出网段时连接对端就是那一层代理，信任它写的最右项；列出网段时对端不在其中的请求忽略转发头，
    /// 取连接对端。转发头缺失、超预算或无法解析时返回 `None`，由调用方决定回落。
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

    /// 连接对端是否是可信代理：没有列出网段时对端就是那一层代理；列出网段时对端要落在其中。
    pub(crate) fn trusts_peer<T>(&self, request: &axum::http::Request<T>) -> bool {
        self.proxies.is_empty()
            || request
                .extensions()
                .get::<ConnectInfo<SocketAddr>>()
                .is_some_and(|ConnectInfo(peer)| self.trusts(peer.ip()))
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

/// 解析不出时不写扩展，handler 的 `ClientIp` 回落到连接对端；没有自定义限流 key 时这个请求已在限流处得到 503。
pub(crate) async fn attach(
    client: ForwardedClient,
    metrics: SecurityMetrics,
    mut request: Request,
    next: Next,
) -> Response {
    if client.ignores_peer(&request) && forwarded::carries_forwarded(request.headers()) {
        forwarded::record_untrusted_peer(&metrics);
    }
    if let Some(address) = client.resolve(&request) {
        request.extensions_mut().insert(ClientIp(address));
    }
    next.run(request).await
}
