//! 直接连到本进程的对端 socket 地址。反向代理之后它是代理的地址；要客户端地址读 [`ClientIp`](crate::ClientIp)。

use crate::http::Extensions;
use crate::http::extract::{ConnectInfo, FromRequestParts, OptionalFromRequestParts};
use crate::http::request::Parts;
use std::convert::Infallible;
use std::net::SocketAddr;

/// 与本进程建立 TCP 连接的一端，含端口，不受任何转发头影响。没有连接信息的请求（非 kxed host）提取失败，`Option<PeerAddr>` 得到 `None`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PeerAddr(pub SocketAddr);

impl PeerAddr {
    /// 与提取器同一结论，供只拿到扩展的入口使用。
    pub fn from_extensions(extensions: &Extensions) -> Option<Self> {
        let ConnectInfo(peer) = extensions.get::<ConnectInfo<SocketAddr>>()?;
        Some(Self(*peer))
    }
}

impl std::fmt::Display for PeerAddr {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, formatter)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for PeerAddr {
    type Rejection = crate::AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Self::from_extensions(&parts.extensions)
            .ok_or_else(crate::AppErr::request_context_unavailable)
    }
}

impl<S: Send + Sync> OptionalFromRequestParts<S> for PeerAddr {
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

    #[tokio::test]
    async fn the_peer_is_the_connection_even_when_a_client_address_was_resolved() {
        let mut request = ::http::Request::new(());
        let peer: SocketAddr = "10.0.0.5:4000".parse().unwrap();
        request.extensions_mut().insert(ConnectInfo(peer));
        request
            .extensions_mut()
            .insert(crate::ClientIp("203.0.113.7".parse().unwrap()));
        let mut parts = request.into_parts().0;
        let found = <PeerAddr as FromRequestParts<()>>::from_request_parts(&mut parts, &())
            .await
            .unwrap();
        assert_eq!(found, PeerAddr(peer));
        assert_eq!(found.to_string(), "10.0.0.5:4000");

        let mut bare = ::http::Request::new(()).into_parts().0;
        let missing =
            <PeerAddr as OptionalFromRequestParts<()>>::from_request_parts(&mut bare, &())
                .await
                .unwrap();
        assert_eq!(missing, None);
        let rejected = <PeerAddr as FromRequestParts<()>>::from_request_parts(&mut bare, &())
            .await
            .unwrap_err();
        assert_eq!(rejected.code(), Some("request_context_unavailable"));
    }
}
