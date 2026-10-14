//! 登录请求的来源地址，交给 `AccountService::login` 按来源限流。

use crate::fly::FlyAccounts;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use kxed_core::ClientIp;
use std::convert::Infallible;
use std::net::IpAddr;
use std::sync::Arc;

/// 与 handler 参数 `ClientIp` 同一个地址：Security 按 `security.trusted_proxy` 还原的客户端，其余情况是连接对端。
/// 转发头取不到时同样退回对端：登录限流不能因入口配置失效拒绝全部登录。
pub(super) struct LoginSource(pub Option<IpAddr>);

impl FromRequestParts<Arc<FlyAccounts>> for LoginSource {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        _accounts: &Arc<FlyAccounts>,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self(
            ClientIp::from_extensions(&parts.extensions).map(|ClientIp(ip)| ip),
        ))
    }
}
