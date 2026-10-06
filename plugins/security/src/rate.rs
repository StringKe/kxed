use crate::{TrustedProxyConfig, TrustedProxyPolicy};
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use kxed_core::forwarded_client;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::net::{IpAddr, SocketAddr};
use tower_governor::errors::GovernorError;
use tower_governor::key_extractor::KeyExtractor;

/// 来源 IP hash 到固定数量的 bucket，限制 limiter key 基数；全局限流与分档限流共用同一个 key。
#[derive(Clone)]
pub(crate) struct ClientKey {
    policy: TrustedProxyPolicy,
    buckets: u32,
    hash_builder: RandomState,
}

impl ClientKey {
    pub(crate) fn new(config: &TrustedProxyConfig) -> Self {
        Self {
            policy: config.policy,
            buckets: config.rate_key_buckets,
            hash_builder: RandomState::new(),
        }
    }

    fn bucket(&self, address: IpAddr) -> u32 {
        (self.hash_builder.hash_one(address) % u64::from(self.buckets)) as u32
    }

    /// host 未注入 ConnectInfo（非 kxed host 或单测 oneshot）时为 `Ok(None)`，全部请求共用一个 key；
    /// header 失效时不回落到连接对端，否则全部请求并到代理 IP 一个 key，按合同返回 503。
    pub(crate) fn client<T>(&self, request: &Request<T>) -> Result<Option<IpAddr>, NoClient> {
        match self.policy {
            TrustedProxyPolicy::Unset | TrustedProxyPolicy::Peer => Ok(request
                .extensions()
                .get::<ConnectInfo<SocketAddr>>()
                .map(|ConnectInfo(peer)| peer.ip())),
            TrustedProxyPolicy::ForwardedHeaders => forwarded_client(request.headers())
                .map(Some)
                .ok_or(NoClient),
        }
    }
}

/// `forwarded_headers` 策略下来源 header 缺失、超预算或无法解析。
pub(crate) struct NoClient;

impl KeyExtractor for ClientKey {
    type Key = u32;

    fn extract<T>(&self, request: &Request<T>) -> Result<Self::Key, GovernorError> {
        let client = self.client(request).map_err(|NoClient| unavailable())?;
        Ok(client.map_or(0, |address| self.bucket(address)))
    }
}

fn unavailable() -> GovernorError {
    GovernorError::Other {
        code: StatusCode::SERVICE_UNAVAILABLE,
        msg: None,
        headers: None,
    }
}
