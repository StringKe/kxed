//! 登录请求的来源地址，交给 `AccountService::login` 按来源限流。

use crate::fly::FlyAccounts;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use kxed_core::forwarded_client;
use std::convert::Infallible;
use std::net::IpAddr;
use std::sync::Arc;

/// 采信 forwarded header 时（`forwarded_headers`，或 `inherit` 跟随 Security 的同名策略）按 `kxed_core::forwarded_client` 取来源；
/// 取不到、超预算或解析失败时退回对端：登录限流不能因入口配置失效拒绝全部登录。
pub(super) struct LoginSource(pub Option<IpAddr>);

impl FromRequestParts<Arc<FlyAccounts>> for LoginSource {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        accounts: &Arc<FlyAccounts>,
    ) -> Result<Self, Self::Rejection> {
        let trusts_forwarded = accounts
            .installed()
            .is_ok_and(|installed| installed.trusts_forwarded);
        let peer = crate::http::peer_addr(&parts.extensions).map(|peer| peer.ip());
        if trusts_forwarded {
            if let Some(client) = forwarded_client(&parts.headers) {
                return Ok(Self(Some(client)));
            }
        }
        Ok(Self(peer))
    }
}
