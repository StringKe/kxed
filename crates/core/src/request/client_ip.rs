//! 客户端地址的唯一来源。SecurityPlugin 按 `security.trusted_proxy` 还原后写进请求扩展，没有它时就是连接对端；
//! 限流、Fly 登录来源、Livecell 准入、WebSocket 来源配额与业务代码都读这一个值，不自己解析转发头。

use crate::http::Extensions;
use crate::http::extract::{ConnectInfo, FromRequestParts, OptionalFromRequestParts};
use crate::http::request::Parts;
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};

/// 发起请求的客户端 IP。`security.trusted_proxy.policy = "forwarded_headers"` 时取可信代理链上第一个不可信地址，其余情况与转发头取不到时是连接对端。没有连接信息的请求（非 kxed host）提取失败，`Option<ClientIp>` 得到 `None`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ClientIp(pub IpAddr);

impl ClientIp {
    /// 与提取器同一结论，供只拿到扩展的入口（tonic service、`AppCtx::from_extensions`）使用。
    pub fn from_extensions(extensions: &Extensions) -> Option<Self> {
        extensions
            .get::<Self>()
            .map(|ip| Self(ip.0.to_canonical()))
            .or_else(|| {
                let ConnectInfo(peer) = extensions.get::<ConnectInfo<SocketAddr>>()?;
                Some(Self(peer.ip().to_canonical()))
            })
    }

    /// 按来源计数时的 key：[`source_prefix`](crate::source_prefix) 的结果，IPv4 取地址，IPv6 取 /64，与框架限流同一口径。
    pub fn bucket(self) -> IpAddr {
        crate::source_prefix(self.0)
    }
}

impl std::fmt::Display for ClientIp {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, formatter)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for ClientIp {
    type Rejection = crate::AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Self::from_extensions(&parts.extensions)
            .ok_or_else(crate::AppErr::request_context_unavailable)
    }
}

impl<S: Send + Sync> OptionalFromRequestParts<S> for ClientIp {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> Result<Option<Self>, Self::Rejection> {
        Ok(Self::from_extensions(&parts.extensions))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::Request;

    fn parts(peer: Option<&str>, resolved: Option<&str>) -> Parts {
        let mut request = ::http::Request::new(());
        if let Some(peer) = peer {
            let peer: SocketAddr = peer.parse().unwrap();
            request.extensions_mut().insert(ConnectInfo(peer));
        }
        if let Some(resolved) = resolved {
            request
                .extensions_mut()
                .insert(ClientIp(resolved.parse().unwrap()));
        }
        request.into_parts().0
    }

    async fn extract(mut parts: Parts) -> Option<ClientIp> {
        <ClientIp as OptionalFromRequestParts<()>>::from_request_parts(&mut parts, &())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn the_resolved_address_wins_over_the_peer_and_the_peer_is_the_fallback() {
        let resolved = extract(parts(Some("10.0.0.5:4000"), Some("203.0.113.7"))).await;
        assert_eq!(resolved.unwrap().to_string(), "203.0.113.7");
        let peer = extract(parts(Some("192.0.2.9:4000"), None)).await;
        assert_eq!(peer, Some(ClientIp("192.0.2.9".parse().unwrap())));
        let mapped = extract(parts(Some("[::ffff:192.0.2.9]:4000"), None)).await;
        assert_eq!(mapped, Some(ClientIp("192.0.2.9".parse().unwrap())));
        assert_eq!(extract(parts(None, None)).await, None);
        let mut missing = parts(None, None);
        let rejected = <ClientIp as FromRequestParts<()>>::from_request_parts(&mut missing, &())
            .await
            .unwrap_err();
        assert_eq!(rejected.code(), Some("request_context_unavailable"));
    }

    #[test]
    fn the_bucket_groups_ipv6_by_64_like_the_framework_limits() {
        let bucket = |value: &str| ClientIp(value.parse().unwrap()).bucket();
        assert_eq!(bucket("2001:db8:1:2::7"), bucket("2001:db8:1:2:ffff::1"));
        assert_ne!(bucket("2001:db8:1:2::7"), bucket("2001:db8:1:3::7"));
        assert_eq!(bucket("::ffff:192.0.2.1").to_string(), "192.0.2.1");
        assert_eq!(
            bucket("192.0.2.1"),
            crate::source_prefix("192.0.2.1".parse().unwrap())
        );
    }

    #[test]
    fn the_handler_context_reports_the_same_address_as_the_extractor() {
        let mut parts = parts(Some("10.0.0.5:4000"), Some("203.0.113.7"));
        let context = crate::RequestContext::new("request", crate::plugin::AppState::default());
        parts.extensions.insert(context);
        let ctx = crate::AppCtx::from_extensions(&parts.extensions).unwrap();
        assert_eq!(ctx.client_ip(), Some("203.0.113.7".parse().unwrap()));
        assert_eq!(crate::AppCtx::new(ctx.app_state()).client_ip(), None);
    }
}
