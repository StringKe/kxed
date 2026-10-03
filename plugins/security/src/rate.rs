use crate::{TrustedProxyConfig, TrustedProxyPolicy};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode};
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::net::{IpAddr, SocketAddr};
use tower_governor::errors::GovernorError;
use tower_governor::key_extractor::KeyExtractor;

const MAX_FORWARDED_HEADER_BYTES: usize = 2_048;
const X_FORWARDED_FOR: &str = "x-forwarded-for";
const X_REAL_IP: &str = "x-real-ip";
const FORWARDED: &str = "forwarded";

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
            TrustedProxyPolicy::Disabled => Ok(request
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

/// 只信任一层代理：它追加的是 `X-Forwarded-For` 的最右一项，左侧各项都可能由客户端伪造。
fn forwarded_client(headers: &HeaderMap) -> Option<IpAddr> {
    let mut total = 0_usize;
    for name in [X_FORWARDED_FOR, X_REAL_IP, FORWARDED] {
        for value in headers.get_all(name) {
            total = total
                .checked_add(value.as_bytes().len())
                .filter(|total| *total <= MAX_FORWARDED_HEADER_BYTES)?;
        }
    }
    if let Some(value) = headers.get_all(X_FORWARDED_FOR).iter().next_back() {
        let rightmost = value.to_str().ok()?.rsplit(',').next()?;
        return rightmost.trim().parse().ok();
    }
    if let Some(value) = headers.get(X_REAL_IP) {
        return value.to_str().ok()?.trim().parse().ok();
    }
    let value = headers.get_all(FORWARDED).iter().next_back()?;
    let element = value.to_str().ok()?.rsplit(',').next()?;
    element.split(';').find_map(|pair| {
        let (name, node) = pair.trim().split_once('=')?;
        name.eq_ignore_ascii_case("for")
            .then(|| forwarded_node(node))
            .flatten()
    })
}

/// RFC 7239 node：`192.0.2.1`、`"192.0.2.1:80"`、`"[2001:db8::1]:4711"`。
fn forwarded_node(node: &str) -> Option<IpAddr> {
    let node = node.trim().trim_matches('"');
    if let Some(rest) = node.strip_prefix('[') {
        return rest.split(']').next()?.parse().ok();
    }
    node.parse::<IpAddr>()
        .ok()
        .or_else(|| node.parse::<SocketAddr>().ok().map(|address| address.ip()))
}

fn unavailable() -> GovernorError {
    GovernorError::Other {
        code: StatusCode::SERVICE_UNAVAILABLE,
        msg: None,
        headers: None,
    }
}
