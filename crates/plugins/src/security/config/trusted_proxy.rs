use super::{SecurityConfig, section_error};
use ipnet::IpNet;
use kxed_core::http::{HeaderName, HeaderValue};
use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use kxed_utils::net::CidrSet;
use serde::Deserialize;
use std::fmt;
use std::sync::Arc;

const MAX_RATE_KEY_BUCKETS: u32 = 65_536;
const MAX_TRUSTED_CIDRS: usize = 1_024;
const MAX_HEADER_NAME_BYTES: usize = 128;
const MIN_ORIGIN_SECRET_BYTES: usize = 16;
const MAX_ORIGIN_SECRET_BYTES: usize = 1_024;
const MAX_ORIGIN_SECRETS: usize = 16;

/// `security.trusted_proxy` 可信反向代理与全局限流键桶配置。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct TrustedProxyConfig {
    /// 代理转发头采信策略（默认 `Unset`）。
    pub policy: TrustedProxyPolicy,
    /// 进程内全局限流的哈希桶数量（`1..=65536`，默认 `4096`）。
    pub rate_key_buckets: u32,
    /// 可信代理的 IP 或 CIDR 网段列表（仅在 `policy = "forwarded_headers"` 下允许配置，最多 1024 项；为空时信任直连对端写入的最右项）。
    pub cidrs: Vec<String>,
    /// 外置 WAF/CDN 写入真实客户端 IP 的自定义请求头名（如 `CF-Connecting-IP`、`Ali-CDN-Real-IP`；仅在 `policy = "forwarded_headers"` 下允许配置）。
    #[serde(default)]
    pub client_ip_header: Option<String>,
    /// 是否采信可信代理传入的 `X-Forwarded-Host` 作为权威对外主机（默认 `false`；仅在 `policy = "forwarded_headers"` 下允许开启）。
    #[serde(default)]
    pub trust_forwarded_host: bool,
    /// 外置 WAF/CDN 回源鉴权自定义请求头名（须与 `origin_secret` 或 `origin_secrets` 成对配置）。
    #[serde(default)]
    pub origin_secret_header: Option<String>,
    /// 外置 WAF/CDN 回源鉴权共享秘钥（至少 16 字节，须与 `origin_secret_header` 成对配置；可与 `origin_secrets` 并存用于零停机轮换）。
    #[serde(default)]
    pub origin_secret: Option<String>,
    /// 外置 WAF/CDN 回源鉴权多值秘钥列表（用于零停机双秘钥轮换，与 `origin_secret` 并存时合并去重校验）。
    #[serde(default)]
    pub origin_secrets: Vec<SecretString>,
}

impl fmt::Debug for TrustedProxyConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TrustedProxyConfig")
            .field("policy", &self.policy)
            .field("rate_key_buckets", &self.rate_key_buckets)
            .field("cidrs", &self.cidrs)
            .field("client_ip_header", &self.client_ip_header)
            .field("trust_forwarded_host", &self.trust_forwarded_host)
            .field("origin_secret_header", &self.origin_secret_header)
            .field(
                "origin_secret",
                &self.origin_secret.as_ref().map(|_| "<redacted>"),
            )
            .field("origin_secrets", &self.origin_secrets)
            .finish()
    }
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
        self.networks()?;
        self.validate_client_ip_header()?;
        self.validate_trust_forwarded_host()?;
        self.validate_origin_secret()
    }

    fn validate_client_ip_header(&self) -> Result<(), ConfigError> {
        let Some(header) = self.client_ip_header.as_deref() else {
            return Ok(());
        };
        if self.policy != TrustedProxyPolicy::ForwardedHeaders {
            return Err(section_error(
                "trusted_proxy.client_ip_header requires trusted_proxy.policy = \"forwarded_headers\"",
            ));
        }
        parse_header_name(header, "trusted_proxy.client_ip_header").map(drop)
    }

    fn validate_trust_forwarded_host(&self) -> Result<(), ConfigError> {
        if self.trust_forwarded_host && self.policy != TrustedProxyPolicy::ForwardedHeaders {
            return Err(section_error(
                "trusted_proxy.trust_forwarded_host requires trusted_proxy.policy = \"forwarded_headers\"",
            ));
        }
        Ok(())
    }

    fn validate_origin_secret(&self) -> Result<(), ConfigError> {
        let has_secrets = self.origin_secret.is_some() || !self.origin_secrets.is_empty();
        match (self.origin_secret_header.as_deref(), has_secrets) {
            (None, false) => Ok(()),
            (Some(_), false) | (None, true) => Err(section_error(
                "trusted_proxy.origin_secret_header and trusted_proxy.origin_secret/origin_secrets must be set together",
            )),
            (Some(header), true) => {
                parse_header_name(header, "trusted_proxy.origin_secret_header")?;
                if self.origin_secrets.len() > MAX_ORIGIN_SECRETS {
                    return Err(section_error(format!(
                        "trusted_proxy.origin_secrets must contain at most {MAX_ORIGIN_SECRETS} entries"
                    )));
                }
                if let Some(secret) = self.origin_secret.as_deref() {
                    validate_secret_value(secret, "trusted_proxy.origin_secret")?;
                }
                for (index, secret) in self.origin_secrets.iter().enumerate() {
                    validate_secret_value(
                        secret.expose_secret(),
                        &format!("trusted_proxy.origin_secrets[{index}]"),
                    )?;
                }
                Ok(())
            }
        }
    }

    /// 返回已校验的自定义客户端 IP 请求头名。
    pub fn client_ip_header_name(&self) -> Option<HeaderName> {
        self.client_ip_header.as_deref().map(|header| {
            HeaderName::from_bytes(header.as_bytes())
                .expect("validated trusted_proxy.client_ip_header parses")
        })
    }

    /// 返回是否启用了回源秘钥校验。
    pub(crate) fn has_origin_secrets(&self) -> bool {
        self.origin_secret_header.is_some()
            && (self.origin_secret.is_some() || !self.origin_secrets.is_empty())
    }

    /// 返回已校验的回源秘钥请求头名与合并去重后的秘钥字节列表。
    pub(crate) fn origin_secret_set(&self) -> Option<(HeaderName, Vec<Arc<[u8]>>)> {
        let header = self.origin_secret_header.as_deref()?;
        let mut secrets: Vec<Arc<[u8]>> = Vec::new();
        let mut push_unique = |bytes: &[u8]| {
            if !secrets.iter().any(|existing| existing.as_ref() == bytes) {
                secrets.push(Arc::from(bytes));
            }
        };
        if let Some(secret) = self.origin_secret.as_deref() {
            push_unique(secret.as_bytes());
        }
        for secret in &self.origin_secrets {
            push_unique(secret.expose_secret().as_bytes());
        }
        if secrets.is_empty() {
            return None;
        }
        let name = HeaderName::from_bytes(header.as_bytes())
            .expect("validated trusted_proxy.origin_secret_header parses");
        Some((name, secrets))
    }

    /// 解析已配置的代理 IP 与 CIDR 网段；报错仅包含数组下标，不回显原始配置字符串。
    pub fn networks(&self) -> Result<Vec<IpNet>, ConfigError> {
        self.cidrs
            .iter()
            .enumerate()
            .map(|(index, value)| {
                kxed_utils::net::parse_cidr_or_ip(value).map_err(|_| {
                    section_error(format!(
                        "trusted_proxy.cidrs[{index}] must be an IP address or CIDR network"
                    ))
                })
            })
            .collect()
    }

    /// 解析已配置的代理 IP 与 CIDR 网段为支持二分查找的 [`CidrSet`]；报错仅包含数组下标，不回显原始配置字符串。
    pub fn cidr_set(&self) -> Result<CidrSet, ConfigError> {
        self.networks().map(CidrSet::from_networks)
    }
}

fn validate_secret_value(secret: &str, field: &str) -> Result<(), ConfigError> {
    if secret.len() < MIN_ORIGIN_SECRET_BYTES {
        return Err(section_error(format!(
            "{field} must be at least {MIN_ORIGIN_SECRET_BYTES} bytes"
        )));
    }
    if secret.len() > MAX_ORIGIN_SECRET_BYTES
        || secret.bytes().any(|b| b <= 0x20 || b == 0x7f)
        || HeaderValue::from_str(secret).is_err()
    {
        return Err(section_error(format!(
            "{field} must be a valid non-whitespace bounded HTTP header value"
        )));
    }
    Ok(())
}

fn parse_header_name(raw: &str, field: &str) -> Result<HeaderName, ConfigError> {
    if raw.is_empty() || raw.len() > MAX_HEADER_NAME_BYTES {
        return Err(section_error(format!(
            "{field} must be a valid HTTP header name"
        )));
    }
    HeaderName::from_bytes(raw.as_bytes())
        .map_err(|_| section_error(format!("{field} must be a valid HTTP header name")))
}
