use crate::security::guards::Guard;
use crate::security::guards::client_ip::ForwardedClient;
use crate::security::reject::{forwarded_header_unavailable, too_many_requests_response};
use crate::security::{
    SecurityMetrics, SecurityRejectReason, TrustedProxyConfig, TrustedProxyPolicy,
};
use governor::clock::{Clock, DefaultClock};
use governor::state::keyed::DefaultKeyedStateStore;
use governor::{Quota, RateLimiter};
use kxed_core::http::{ConnectInfo, HeaderMap, Request, Response};
use kxed_core::{ClientIp, source_prefix};
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hash};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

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

    pub(crate) fn bucket_key<T>(&self, request: &Request<T>) -> Result<u32, NoClient> {
        match self.client(request)? {
            Client::Custom(key) => Ok(self.bucket(key)),
            Client::Address(address) => Ok(address.map_or(0, |address| self.bucket(address))),
        }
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

type KeyedLimiter = RateLimiter<u32, DefaultKeyedStateStore<u32>, DefaultClock>;

/// 直调 `governor 0.10` 的进程内全局限流守卫。
pub(crate) struct GovernorGuard {
    key: ClientKey,
    limiter: KeyedLimiter,
    metrics: SecurityMetrics,
}

impl GovernorGuard {
    pub(crate) fn new(
        key: ClientKey,
        period: Duration,
        burst: u32,
        metrics: SecurityMetrics,
    ) -> Option<Self> {
        let burst = NonZeroU32::new(burst)?;
        let quota = Quota::with_period(period)?.allow_burst(burst);
        Some(Self {
            key,
            limiter: RateLimiter::keyed(quota),
            metrics,
        })
    }
}

impl Guard for GovernorGuard {
    type Ctx = ();

    fn enter(&self, request: &mut Request) -> Result<(), Box<Response>> {
        let bucket = match self.key.bucket_key(request) {
            Ok(bucket) => bucket,
            Err(NoClient) => return Err(Box::new(forwarded_header_unavailable(&self.metrics))),
        };
        match self.limiter.check_key(&bucket) {
            Ok(()) => Ok(()),
            Err(not_until) => {
                let wait = not_until
                    .wait_time_from(self.limiter.clock().now())
                    .as_secs();
                self.metrics.record(SecurityRejectReason::RateLimit);
                Err(Box::new(too_many_requests_response(wait)))
            }
        }
    }
}
