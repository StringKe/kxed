//! host 准入层与维护 stage 的来源地址。
//! 两者在 Security 外侧，请求里还没有 SecurityPlugin 写入的 `ClientIp`，这里按它生效的 `security.trusted_proxy` 同一规则还原一次，按来源计数与 handler 读到的来源一致。

use crate::plugin::AppState;
use axum::extract::{ConnectInfo, Request};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
pub(super) struct Sources {
    /// `forwarded_headers` 策略下的可信代理网段；为空时连接对端是唯一一层代理。`None` 是按连接对端计。
    forwarded: Option<Arc<[ipnet::IpNet]>>,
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
            proxies.networks().ok().map(Arc::from)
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
            forwarded: Some(proxies.into()),
        }
    }

    /// 与 `ClientIp` 同一结论：转发头取不到时回落到连接对端，没有连接信息时为 `None`。
    pub(super) fn of(&self, request: &Request) -> Option<IpAddr> {
        let peer = request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(peer)| peer.ip());
        let Some(proxies) = &self.forwarded else {
            return peer;
        };
        let headers = request.headers();
        let trusts = |address: IpAddr| {
            let address = address.to_canonical();
            proxies.iter().any(|network| network.contains(&address))
        };
        let forwarded = if proxies.is_empty() {
            kxed_core::forwarded_client(headers)
        } else {
            match peer {
                Some(peer) if !trusts(peer) => return Some(peer),
                Some(_) => kxed_core::forwarded_client_through(headers, trusts),
                None => None,
            }
        };
        forwarded.or(peer).map(|ip| ip.to_canonical())
    }
}
