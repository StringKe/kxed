//! 登录请求的来源地址，交给 `AccountService::login` 按来源限流。

use crate::fly::FlyAccounts;
use crate::TrustedProxyMode;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use kxed_core::forwarded_client;
use std::convert::Infallible;
use std::net::IpAddr;
use std::sync::Arc;

/// 默认只认连接对端。`forwarded_headers` 时按 `kxed_core::forwarded_client` 取可信代理写入的来源；
/// 取不到、超预算或解析失败时退回对端：登录限流不能因入口配置失效拒绝全部登录。
pub(super) struct LoginSource(pub Option<IpAddr>);

impl FromRequestParts<Arc<FlyAccounts>> for LoginSource {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        accounts: &Arc<FlyAccounts>,
    ) -> Result<Self, Self::Rejection> {
        let mode = accounts
            .installed()
            .map(|installed| installed.config.trusted_proxy)
            .unwrap_or_default();
        let peer = crate::http::peer_addr(&parts.extensions).map(|peer| peer.ip());
        if mode == TrustedProxyMode::ForwardedHeaders {
            if let Some(client) = forwarded_client(&parts.headers) {
                return Ok(Self(Some(client)));
            }
        }
        Ok(Self(peer))
    }
}
