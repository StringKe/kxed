use crate::client_meta::ip::{IpDatabase, IpInfo, resolve_ip_info_with_edge_headers};
use kxed_core::http::extract::{FromRequestParts, OptionalFromRequestParts};
use kxed_core::http::{HeaderMap, request::Parts};
use kxed_core::{AppCtx, AppErr, ClientIp};
use std::net::IpAddr;

/// 从任意持有 [`AppCtx`] 的上下文查询 IP 地理与 ASN 信息；未注册 [`ClientMetaPlugin`](crate::client_meta::ClientMetaPlugin) 时返回 500 `state_not_registered`。
pub trait AppCtxIp {
    /// 查询 `ip` 在当前 MMDB 中的记录；地址未命中时返回 `Ok(None)`。
    fn ip_info(&self, ip: IpAddr) -> Result<Option<IpInfo>, AppErr>;

    /// 优先解析受信任 CDN（Cloudflare / CloudFront）边缘头，缺失字段自动回退查询当前 MMDB。
    fn ip_info_with_edge_headers(
        &self,
        headers: &HeaderMap,
        ip: Option<IpAddr>,
    ) -> Result<Option<IpInfo>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxIp for C {
    #[track_caller]
    fn ip_info(&self, ip: IpAddr) -> Result<Option<IpInfo>, AppErr> {
        Ok(self.as_ref().require_state::<IpDatabase>()?.lookup(ip)?)
    }

    #[track_caller]
    fn ip_info_with_edge_headers(
        &self,
        headers: &HeaderMap,
        ip: Option<IpAddr>,
    ) -> Result<Option<IpInfo>, AppErr> {
        let db = self.as_ref().state::<IpDatabase>();
        Ok(resolve_ip_info_with_edge_headers(
            headers,
            db.as_deref(),
            ip,
        )?)
    }
}

/// 查当前请求的 [`ClientIp`]：经 SecurityPlugin 的 `trusted_proxy` 还原后的地址，没有它时是连接对端。
async fn of_request(parts: &mut Parts) -> Result<Option<IpInfo>, AppErr> {
    let ClientIp(ip) = <ClientIp as FromRequestParts<()>>::from_request_parts(parts, &()).await?;
    AppCtx::from_extensions(&parts.extensions)?.ip_info(ip)
}

/// 提取当前请求的 IP 信息；库里没有这个地址时各字段都是 `None`，要区分时提取 `Option<IpInfo>`。
impl<S: Send + Sync> FromRequestParts<S> for IpInfo {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, AppErr> {
        Ok(of_request(parts).await?.unwrap_or_default())
    }
}

/// 库里没有这个地址时是 `None`；没有注册 `ClientMetaPlugin` 或记录损坏时仍是错误，不当作查不到。
impl<S: Send + Sync> OptionalFromRequestParts<S> for IpInfo {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Option<Self>, AppErr> {
        of_request(parts).await
    }
}
