use super::{section_error, SecurityConfig};
use ipnet::{IpNet, Ipv4Net};
use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use std::collections::HashSet;
use std::net::IpAddr;
use std::time::Duration;

const MAX_RATE: u64 = 1_000_000;
const MAX_RATE_KEY_BUCKETS: u32 = 65_536;
const MAX_TRUSTED_CIDRS: usize = 64;
const MAX_ROUTES: usize = 32;
const MAX_PATH_PREFIX_BYTES: usize = 256;
const MAX_BACKEND_TIMEOUT: Duration = Duration::from_secs(5);

/// `security.rate_limit` 配置：管理全局速率、突发容量、路径前缀分档与计数后端。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct RateLimitConfig {
    /// 限流计数后端类型（`memory` 或 `redis`）。
    pub backend: RateLimitBackendKind,
    /// 全局限流每秒恢复的请求数（`1..=1000000`，默认 `100`）。
    pub requests_per_second: u32,
    /// 全局限流允许瞬时突发的请求上限（`1..=1000000`，默认 `200`）。
    pub burst: u32,
    /// 按最长路径前缀匹配的分档限流规则列表（最多 32 项）。
    #[serde(default)]
    pub routes: Vec<RouteRateLimitConfig>,
    /// Redis 限流后端单次判定的超时上限（`1ms..=5s`，默认 `100ms`；超时返回 503）。
    #[serde(with = "kxed_duration")]
    pub backend_timeout: Duration,
}

/// `security.rate_limit.backend` 可选的限流计数后端。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RateLimitBackendKind {
    /// 进程内内存 GCRA 计数（默认）。
    Memory,
    /// 基于 `RedisPlugin` 连接池的跨实例共享 GCRA 计数（支持 `valkey` 别名）。
    #[serde(alias = "valkey")]
    Redis,
}

/// 叠加在全局限额之上的单条路径前缀分档限流配置。
/// 速率须在 `requests_per_second`、`requests_per_minute`、`requests_per_hour` 三者中恰好指定一项。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct RouteRateLimitConfig {
    /// 以 `/` 开头的未编码路径前缀（最长 256 字节）。
    pub path_prefix: String,
    #[serde(default)]
    pub requests_per_second: Option<u32>,
    #[serde(default)]
    pub requests_per_minute: Option<u32>,
    #[serde(default)]
    pub requests_per_hour: Option<u32>,
    /// 当前分档允许瞬时突发的请求上限（`1..=1000000`）。
    pub burst: u32,
}

/// `security.trusted_proxy` 可信反向代理与全局限流键桶配置。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct TrustedProxyConfig {
    /// 代理转发头采信策略（默认 `Unset`）。
    pub policy: TrustedProxyPolicy,
    /// 进程内全局限流的哈希桶数量（`1..=65536`，默认 `4096`）。
    pub rate_key_buckets: u32,
    /// 可信代理的 IP 或 CIDR 网段列表（仅在 `policy = "forwarded_headers"` 下允许配置，最多 64 项；为空时信任直连对端写入的最右项）。
    pub cidrs: Vec<String>,
}

/// `security.trusted_proxy.policy` 代理转发头采信策略。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrustedProxyPolicy {
    /// 未显式声明代理拓扑，按直连对端 IP 计数并对收到的转发头计数告警。
    Unset,
    /// 明确直连部署，忽略客户端伪造的转发头并按直连对端 IP 计数。
    Peer,
    /// 位于可信反向代理之后，从转发头提取真实客户端 IP 与 `X-Forwarded-Proto`。
    ForwardedHeaders,
}

impl RateLimitConfig {
    pub(super) fn validate(&self) -> Result<(), ConfigError> {
        ensure_rate("rate_limit.requests_per_second", self.requests_per_second)?;
        ensure_rate("rate_limit.burst", self.burst)?;
        ConfigError::ensure_duration_range(
            SecurityConfig::NAMESPACE,
            "rate_limit.backend_timeout",
            self.backend_timeout,
            Duration::from_millis(1),
            MAX_BACKEND_TIMEOUT,
        )?;
        if self.routes.len() > MAX_ROUTES {
            return Err(section_error(format!(
                "rate_limit.routes must contain at most {MAX_ROUTES} entries"
            )));
        }
        let mut prefixes = HashSet::with_capacity(self.routes.len());
        for (index, route) in self.routes.iter().enumerate() {
            let key = format!("rate_limit.routes[{index}]");
            route.validate(&key)?;
            if !prefixes.insert(route.path_prefix.as_str()) {
                return Err(section_error(format!(
                    "{key}.path_prefix duplicates an earlier entry"
                )));
            }
        }
        Ok(())
    }
}

impl RouteRateLimitConfig {
    fn validate(&self, key: &str) -> Result<(), ConfigError> {
        let prefix = &self.path_prefix;
        let escaped = prefix.as_bytes().windows(3).any(|window| {
            window[0] == b'%' && window[1].is_ascii_hexdigit() && window[2].is_ascii_hexdigit()
        });
        if !prefix.starts_with('/')
            || prefix.len() > MAX_PATH_PREFIX_BYTES
            || prefix.contains(['?', '#'])
            || escaped
            || prefix.bytes().any(|byte| byte <= 0x20 || byte == 0x7f)
        {
            return Err(section_error(format!(
                "{key}.path_prefix must start with `/`, be at most {MAX_PATH_PREFIX_BYTES} bytes, and contain no query, fragment, percent escape, whitespace, or control characters"
            )));
        }
        let rates = self.rates();
        let mut set = rates
            .iter()
            .filter_map(|(name, count, _)| count.map(|count| (*name, count)));
        let (Some((name, count)), None) = (set.next(), set.next()) else {
            return Err(section_error(format!(
                "{key} must set exactly one of requests_per_second, requests_per_minute, requests_per_hour"
            )));
        };
        ensure_rate(&format!("{key}.{name}"), count)?;
        ensure_rate(&format!("{key}.burst"), self.burst)
    }

    pub(crate) fn emission(&self) -> Duration {
        self.rates()
            .into_iter()
            .find_map(|(_, count, period)| count.map(|count| emission(period, count)))
            .expect("validated route rate sets exactly one rate")
    }

    fn rates(&self) -> [(&'static str, Option<u32>, Duration); 3] {
        [
            ("requests_per_second", self.requests_per_second, SECOND),
            ("requests_per_minute", self.requests_per_minute, MINUTE),
            ("requests_per_hour", self.requests_per_hour, HOUR),
        ]
    }
}

const SECOND: Duration = Duration::from_secs(1);
const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(3_600);

pub(crate) fn emission(period: Duration, count: u32) -> Duration {
    let nanos = period.as_nanos().div_ceil(u128::from(count.max(1)));
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
}

impl RateLimitConfig {
    pub(crate) fn emission(&self) -> Duration {
        emission(SECOND, self.requests_per_second)
    }
}

impl TrustedProxyConfig {
    pub(super) fn validate(&self) -> Result<(), ConfigError> {
        ConfigError::ensure_range(
            SecurityConfig::NAMESPACE,
            "trusted_proxy.rate_key_buckets",
            u64::from(self.rate_key_buckets),
            1,
            u64::from(MAX_RATE_KEY_BUCKETS),
        )?;
        if self.cidrs.len() > MAX_TRUSTED_CIDRS {
            return Err(section_error(format!(
                "trusted_proxy.cidrs must contain at most {MAX_TRUSTED_CIDRS} entries"
            )));
        }
        if !self.cidrs.is_empty() && self.policy != TrustedProxyPolicy::ForwardedHeaders {
            return Err(section_error(
                "trusted_proxy.cidrs lists the proxies whose forwarded headers are trusted and requires trusted_proxy.policy = \"forwarded_headers\"",
            ));
        }
        self.networks().map(drop)
    }

    /// 解析已配置的代理 IP 与 CIDR 网段；报错仅包含数组下标，不回显原始配置字符串。
    pub fn networks(&self) -> Result<Vec<IpNet>, ConfigError> {
        let network = |(index, value): (usize, &String)| {
            let value = value.trim();
            value
                .parse::<IpNet>()
                .map(canonicalize_net)
                .or_else(|_| {
                    value
                        .parse::<IpAddr>()
                        .map(|ip| IpNet::from(ip.to_canonical()))
                })
                .map_err(|_| {
                    section_error(format!(
                        "trusted_proxy.cidrs[{index}] must be an IP address or CIDR network"
                    ))
                })
        };
        self.cidrs.iter().enumerate().map(network).collect()
    }
}

fn canonicalize_net(net: IpNet) -> IpNet {
    match net {
        IpNet::V6(v6) if v6.prefix_len() >= 96 => v6
            .addr()
            .to_ipv4_mapped()
            .and_then(|v4| Ipv4Net::new(v4, v6.prefix_len() - 96).ok())
            .map_or(IpNet::V6(v6), IpNet::V4),
        other => other,
    }
}

fn ensure_rate(name: &str, value: u32) -> Result<(), ConfigError> {
    ConfigError::ensure_range(
        SecurityConfig::NAMESPACE,
        name,
        u64::from(value),
        1,
        MAX_RATE,
    )
}
