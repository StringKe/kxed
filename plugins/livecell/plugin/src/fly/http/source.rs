//! 登录请求的来源地址，交给 `AccountService::login` 按来源限流。

use crate::fly::FlyAccounts;
use crate::TrustedProxyMode;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use std::convert::Infallible;
use std::net::IpAddr;
use std::sync::Arc;

/// 默认只认连接对端。`forwarded_headers` 时取 X-Forwarded-For 最右一项：那是唯一一层可信代理追加的，
/// 客户端只能写在它左边；取不到或解析失败时退回对端，不采信别的 header。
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
            if let Some(client) = forwarded_client(parts) {
                return Ok(Self(Some(client)));
            }
        }
        Ok(Self(peer))
    }
}

fn forwarded_client(parts: &Parts) -> Option<IpAddr> {
    parts
        .headers
        .get_all("x-forwarded-for")
        .iter()
        .next_back()?
        .to_str()
        .ok()?
        .rsplit(',')
        .next()?
        .trim()
        .parse()
        .ok()
}
