//! `forwarded_headers` 策略下的客户端地址与请求协议解析，确保限流键与业务提取的 `ClientIp` 读取同一次判定结果。

use super::origin_secret::OriginSecretVerified;
use super::{forwarded, Guard};
use crate::security::{SecurityMetrics, TrustedProxyConfig};
use axum::extract::{ConnectInfo, Request};
use axum::http::{HeaderMap, HeaderName};
use axum::response::{IntoResponse, Response};
use kxed_core::{resolve_forwarded_client, ClientIp, RequestScheme, TrustedForwardedHost};
use kxed_utils::net::CidrSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

const X_FORWARDED_HOST: HeaderName = HeaderName::from_static("x-forwarded-host");

#[derive(Clone)]
pub(crate) struct ForwardedClient {
    proxies: Arc<CidrSet>,
    client_ip_header: Option<HeaderName>,
    trust_forwarded_host: bool,
}

impl ForwardedClient {
    pub(crate) fn new(config: &TrustedProxyConfig) -> Self {
        let proxies = config
            .cidr_set()
            .expect("validated trusted_proxy.cidrs parse");
        Self {
            proxies: Arc::new(proxies),
            client_ip_header: config.client_ip_header_name(),
            trust_forwarded_host: config.trust_forwarded_host,
        }
    }

    /// 未配置 `cidrs` 时将连接对端视作唯一代理；配置 `cidrs` 时对端不在网段内直接取对端地址。
    /// 回环对端且完全无转发头时按本机直连放行；配置了 `client_ip_header` 时严格只读该头中的单个合法 IP。
    pub(crate) fn resolve<T>(&self, request: &axum::http::Request<T>) -> Option<IpAddr> {
        let peer = request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(peer)| peer.ip());
        resolve_forwarded_client(
            request.headers(),
            peer,
            !self.proxies.is_empty(),
            |address| self.trusts(address),
            self.client_ip_header.as_ref(),
        )
    }

    pub(crate) fn carries_client_ip_header(&self, headers: &HeaderMap) -> bool {
        self.client_ip_header
            .as_ref()
            .is_some_and(|header| headers.contains_key(header))
    }

    pub(crate) fn carries_forwarded_host(&self, headers: &HeaderMap) -> bool {
        self.trust_forwarded_host && headers.contains_key(&X_FORWARDED_HOST)
    }

    pub(crate) fn trusts_peer<T>(&self, request: &axum::http::Request<T>) -> bool {
        self.proxies.is_empty()
            || request
                .extensions()
                .get::<ConnectInfo<SocketAddr>>()
                .is_some_and(|ConnectInfo(peer)| self.trusts(peer.ip()))
    }

    /// 连接对端可信且携带 `X-Forwarded-Proto` 时采用其协议声明，否则回退至监听器 TLS 扩展。
    pub(crate) fn scheme<T>(&self, request: &axum::http::Request<T>) -> RequestScheme {
        if self.trusts_peer(request) {
            if let Some(proto) = forwarded::forwarded_proto(request.headers()) {
                return if proto.eq_ignore_ascii_case("https") {
                    RequestScheme::Https
                } else {
                    RequestScheme::Http
                };
            }
        }
        RequestScheme::from_extensions(request.extensions())
    }

    fn ignores_peer<T>(&self, request: &axum::http::Request<T>) -> bool {
        let peer = request.extensions().get::<ConnectInfo<SocketAddr>>();
        !self.proxies.is_empty() && peer.is_some_and(|ConnectInfo(peer)| !self.trusts(peer.ip()))
    }

    fn trusts(&self, address: IpAddr) -> bool {
        self.proxies.contains(address)
    }
}

pub(crate) struct AttachForwardedProxy {
    pub(crate) client: ForwardedClient,
    pub(crate) trust_forwarded_host: bool,
    pub(crate) require_origin_secret: bool,
}

impl Guard for AttachForwardedProxy {
    type Ctx = ();

    fn enter(&self, request: &mut Request) -> Result<(), Box<Response>> {
        if !self.client.trusts_peer(request) {
            return Ok(());
        }
        let scheme = self.client.scheme(request);
        request.extensions_mut().insert(scheme);
        if !self.trust_forwarded_host {
            return Ok(());
        }
        if self.require_origin_secret
            && request.extensions().get::<OriginSecretVerified>().is_none()
        {
            return Ok(());
        }
        match TrustedForwardedHost::from_headers(request.headers()) {
            Ok(Some(host)) => {
                request.extensions_mut().insert(host);
                Ok(())
            }
            Ok(None) => Ok(()),
            Err(error) => Err(Box::new(error.into_response())),
        }
    }
}

pub(crate) struct AttachClient {
    pub(crate) client: ForwardedClient,
    pub(crate) metrics: SecurityMetrics,
}

impl Guard for AttachClient {
    type Ctx = ();

    fn enter(&self, request: &mut Request) -> Result<(), Box<Response>> {
        let client = &self.client;
        if client.ignores_peer(request)
            && (forwarded::carries_forwarded(request.headers())
                || client.carries_client_ip_header(request.headers())
                || client.carries_forwarded_host(request.headers()))
        {
            forwarded::record_untrusted_peer(&self.metrics);
        }
        if let Some(address) = client.resolve(request) {
            request
                .extensions_mut()
                .insert(ClientIp(address.to_canonical()));
        }
        let scheme = client.scheme(request);
        request.extensions_mut().insert(scheme);
        Ok(())
    }
}
