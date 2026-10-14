use crate::client_ip::ForwardedClient;
use crate::{TrustedProxyConfig, TrustedProxyPolicy};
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

/// 全局限流把来源 hash 到固定数量的 bucket，限制 tower_governor 表的 key 基数；分档限流按完整 64 位 hash 计数，
/// 低频档位下 bucket 碰撞会让不相关的来源共用分钟到小时级的额度。
#[derive(Clone)]
pub(crate) struct ClientKey {
    policy: TrustedProxyPolicy,
    forwarded: ForwardedClient,
    buckets: u32,
    hash_builder: RandomState,
    custom: Option<Arc<RateKeyFn>>,
}

/// 应用给出的 key 优先；没有时按 `trusted_proxy.policy` 取来源地址。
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

    /// 分档限流的 key：同一来源取值与全局一致，host 未注入 ConnectInfo 时同样共用一个 key。
    pub(crate) fn exact<T>(&self, request: &Request<T>) -> Result<u64, NoClient> {
        Ok(match self.client(request)? {
            Client::Custom(key) => self.hash_builder.hash_one(key),
            Client::Address(address) => {
                address.map_or(0, |address| self.hash_builder.hash_one(address))
            }
        })
    }

    /// 分档计数表满时的溢出 key：IPv6 取 /48，IPv4 取 /24，同一持有者的整段地址共用一份额度。
    /// 应用给出的 key 没有网段层级，返回 `None`。
    pub(crate) fn network<T>(&self, request: &Request<T>) -> Result<Option<u64>, NoClient> {
        Ok(match self.client(request)? {
            Client::Custom(_) => None,
            Client::Address(address) => {
                Some(address.map_or(0, |address| self.hash_builder.hash_one(network(address))))
            }
        })
    }

    /// host 未注入 ConnectInfo（非 kxed host 或单测 oneshot）时为 `Address(None)`，全部请求共用一个 key；
    /// header 失效时不回落到连接对端，否则全部请求并到代理 IP 一个 key，按合同返回 503。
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

    /// 外层的 `client_ip::attach` 已把结论写进扩展，全局与分档限流直接读它，同一请求只解析一次转发头。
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

/// `forwarded_headers` 策略下来源 header 缺失、超预算或无法解析。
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
