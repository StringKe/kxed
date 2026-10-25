use super::{section_error, SecurityConfig};
use ipnet::IpNet;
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

#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct RateLimitConfig {
    pub backend: RateLimitBackendKind,
    pub requests_per_second: u32,
    pub burst: u32,
    #[serde(default)]
    pub routes: Vec<RouteRateLimitConfig>,
    /// Redis 后端每次限流判定等 Redis 的上限，超时按 503 拒绝。
    #[serde(with = "humantime_serde")]
    pub backend_timeout: Duration,
}

/// `memory`（缺省）在进程内计数；`redis` 用 `RedisPlugin` 的连接池（`redis.url` 非空）做集群共享计数，缺时预检与启动同样失败。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RateLimitBackendKind {
    Memory,
    Redis,
}

/// 按路径前缀叠加在全局限额之上的一档；请求只命中最长匹配的一档。
/// 速率在 `requests_per_second`、`requests_per_minute`、`requests_per_hour` 中恰好写一个。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct RouteRateLimitConfig {
    pub path_prefix: String,
    #[serde(default)]
    pub requests_per_second: Option<u32>,
    #[serde(default)]
    pub requests_per_minute: Option<u32>,
    #[serde(default)]
    pub requests_per_hour: Option<u32>,
    pub burst: u32,
}

#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct TrustedProxyConfig {
    pub policy: TrustedProxyPolicy,
    pub rate_key_buckets: u32,
    /// 可信代理的 IP 或 CIDR 网段。为空时连接对端是唯一一层代理，取转发链最右项；非空时只采信对端落在其中的请求，
    /// 并从右向左跳过网段内的地址。只在 `forwarded_headers` 策略下可写。
    pub cidrs: Vec<String>,
}

/// `unset` 与 `peer` 都按连接对端计限流 key；`unset` 表示部署还没声明是否在反向代理之后。
/// 这两种策略下带转发头的请求计入 `kxed_security_forwarded_header_ignore_total` 并限速告警。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrustedProxyPolicy {
    Unset,
    Peer,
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
        // 请求路径解码后才与前缀比较，带 `%XX` 的前缀永远匹配不到。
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

    /// 相邻两次放行的最小间隔，即 GCRA 的发放间隔；只在 `validate` 通过后调用。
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

/// `period` 内放行 `count` 次时的发放间隔，向上取整到纳秒，保证不会多放行。
pub(crate) fn emission(period: Duration, count: u32) -> Duration {
    let nanos = period.as_nanos().div_ceil(u128::from(count.max(1)));
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
}

impl RateLimitConfig {
    /// 全局限额的发放间隔。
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

    /// 错误只给出下标，不回显配置值。
    pub fn networks(&self) -> Result<Vec<IpNet>, ConfigError> {
        let network = |(index, value): (usize, &String)| {
            let value = value.trim();
            value
                .parse::<IpNet>()
                .or_else(|_| value.parse::<IpAddr>().map(IpNet::from))
                .map_err(|_| {
                    section_error(format!(
                        "trusted_proxy.cidrs[{index}] must be an IP address or CIDR network"
                    ))
                })
        };
        self.cidrs.iter().enumerate().map(network).collect()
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
