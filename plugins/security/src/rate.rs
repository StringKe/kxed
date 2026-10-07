use crate::{TrustedProxyConfig, TrustedProxyPolicy};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode};
use kxed_core::{forwarded_client, source_prefix};
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hash};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use tower_governor::errors::GovernorError;
use tower_governor::key_extractor::KeyExtractor;

pub(crate) type RateKeyFn = dyn Fn(&HeaderMap) -> Option<String> + Send + Sync;

/// 来源 hash 到固定数量的 bucket，限制 limiter key 基数；全局限流与分档限流共用同一个 key。
#[derive(Clone)]
pub(crate) struct ClientKey {
    policy: TrustedProxyPolicy,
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
            buckets: config.rate_key_buckets,
            hash_builder: RandomState::new(),
            custom,
        }
    }

    fn bucket(&self, value: impl Hash) -> u32 {
        (self.hash_builder.hash_one(value) % u64::from(self.buckets)) as u32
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
            TrustedProxyPolicy::ForwardedHeaders => {
                Some(forwarded_client(request.headers()).ok_or(NoClient)?)
            }
        };
        Ok(Client::Address(address.map(source_prefix)))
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
