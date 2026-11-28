use crate::security::guards::client_ip::ForwardedClient;
use crate::security::{TrustedProxyConfig, TrustedProxyPolicy};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode};
use kxed_core::{source_prefix, ClientIp};
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hash};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use tower_governor::errors::GovernorError;
use tower_governor::key_extractor::KeyExtractor;

pub(crate) type RateKeyFn = dyn Fn(&HeaderMap) -> Option<String> + Send + Sync;

/// HTTP 限流来源键提取器：全局限流映射至定长哈希桶以约束状态表基数，分档限流使用完整 64 位哈希避免低频档位碰撞。
#[derive(Clone)]
pub(crate) struct ClientKey {
    policy: TrustedProxyPolicy,
    forwarded: ForwardedClient,
    buckets: u32,
    hash_builder: RandomState,
    custom: Option<Arc<RateKeyFn>>,
}

pub(crate) enum Client {
    Custom(String),
    Address(Option<IpAddr>),
}

impl ClientKey {
    pub(crate) fn new(config: &TrustedProxyConfig, custom: Option<Arc<RateKeyFn>>) -> Self {
        Self {
            policy: config.policy,
            forwarded: ForwardedClient::new(config),
            buckets: config.rate_key_buckets,
            hash_builder: RandomState::new(),
            custom,
        }
    }

    fn bucket(&self, value: impl Hash) -> u32 {
        (self.hash_builder.hash_one(value) % u64::from(self.buckets)) as u32
    }

    pub(crate) fn exact<T>(&self, request: &Request<T>) -> Result<u64, NoClient> {
        Ok(match self.client(request)? {
            Client::Custom(key) => self.hash_builder.hash_one(key),
            Client::Address(address) => {
                address.map_or(0, |address| self.hash_builder.hash_one(address))
            }
        })
    }

    /// 计算分档计数主表满载时的网段溢出键（IPv4 `/24`、IPv6 `/48`）；自定义业务键无网段层级，返回 `None`。
    pub(crate) fn network<T>(&self, request: &Request<T>) -> Result<Option<u64>, NoClient> {
        Ok(match self.client(request)? {
            Client::Custom(_) => None,
            Client::Address(address) => {
                Some(address.map_or(0, |address| self.hash_builder.hash_one(network(address))))
            }
        })
    }

    /// `forwarded_headers` 策略下若转发头缺失或超预算直接返回 [`NoClient`]（映射为 503），避免将全部流量塌缩到代理 IP。
    pub(crate) fn client<T>(&self, request: &Request<T>) -> Result<Client, NoClient> {
        if let Some(key) = self
            .custom
            .as_ref()
            .and_then(|custom| custom(request.headers()))
        {
            return Ok(Client::Custom(key));
        }
        let address = match self.policy {
            TrustedProxyPolicy::Unset | TrustedProxyPolicy::Peer => request
                .extensions()
                .get::<ConnectInfo<SocketAddr>>()
                .map(|ConnectInfo(peer)| peer.ip()),
            TrustedProxyPolicy::ForwardedHeaders => Some(self.forwarded_client(request)?),
        };
        Ok(Client::Address(address.map(source_prefix)))
    }

    fn forwarded_client<T>(&self, request: &Request<T>) -> Result<IpAddr, NoClient> {
        match request.extensions().get::<ClientIp>() {
            Some(ClientIp(address)) => Ok(*address),
            None => self.forwarded.resolve(request).ok_or(NoClient),
        }
    }
}

fn network(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V4(v4) => IpAddr::V4(Ipv4Addr::from(u32::from(v4) & !0xff)),
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & !(u128::MAX >> 48))),
    }
}

pub(crate) struct NoClient;

impl KeyExtractor for ClientKey {
    type Key = u32;

    fn extract<T>(&self, request: &Request<T>) -> Result<Self::Key, GovernorError> {
        match self.client(request).map_err(|NoClient| unavailable())? {
            Client::Custom(key) => Ok(self.bucket(key)),
            Client::Address(address) => Ok(address.map_or(0, |address| self.bucket(address))),
        }
    }
}

fn unavailable() -> GovernorError {
    GovernorError::Other {
        code: StatusCode::SERVICE_UNAVAILABLE,
        msg: None,
        headers: None,
    }
}
