//! 登录请求的来源：地址交给 `AccountService::login` 按来源限流，地址与 `User-Agent` 一起写进认证记录。

use crate::livecell::fly::FlyAccounts;
use kxed_core::ClientIp;
use kxed_core::http::extract::FromRequestParts;
use kxed_core::http::{header::USER_AGENT, request::Parts};
use std::convert::Infallible;
use std::net::IpAddr;
use std::sync::Arc;

/// 与 handler 参数 `ClientIp` 同一个地址：Security 按 `security.trusted_proxy` 还原的客户端，其余情况是连接对端。
/// 转发头取不到时同样退回对端：登录限流不能因入口配置失效拒绝全部登录。
pub(super) struct LoginSource {
    pub ip: Option<IpAddr>,
    pub user_agent: Option<String>,
}

impl FromRequestParts<Arc<FlyAccounts>> for LoginSource {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        _accounts: &Arc<FlyAccounts>,
    ) -> Result<Self, Self::Rejection> {
        let user_agent = parts
            .headers
            .get(USER_AGENT)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        Ok(Self {
            ip: ClientIp::from_extensions(&parts.extensions).map(|ClientIp(ip)| ip),
            user_agent,
        })
    }
}
