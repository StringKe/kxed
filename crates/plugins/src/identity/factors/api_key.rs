//! PAT / 个人与服务 API Key 因子：双密钥重叠零停机轮换、`abilities` 白名单、`<=90d` 到期上限、IP/CIDR 与单令牌限流。

use crate::identity::compat::{generate_opaque_token, hash_token, UtcTimestamp};
use crate::identity::config::ApiKeyPolicy;
use crate::identity::error::IdentityError;
use crate::identity::model::ApiKeyMeta;
use ipnet::IpNet;
use kxed_core::SecretString;
use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAX_API_KEY_TTL: Duration = Duration::from_secs(90 * 86_400);

/// 单令牌滑动窗口限流器（防止单把泄漏的 API Key 打爆全局配额）。
#[derive(Clone, Default)]
pub struct ApiKeyRateLimiter {
    windows: Arc<Mutex<HashMap<i64, VecDeque<Instant>>>>,
}

impl ApiKeyRateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 检查并记录单令牌每分钟配额；超限返回 `IdentityError::RateLimited`。
    pub fn check(&self, credential_id: i64, limit_per_min: u32) -> Result<(), IdentityError> {
        if limit_per_min == 0 {
            return Ok(());
        }
        let now = kxed_core::clock::instant();
        let window = Duration::from_secs(60);
        let mut guard = self.windows.lock();
        let queue = guard.entry(credential_id).or_default();
        while let Some(&front) = queue.front() {
            if now.saturating_duration_since(front) >= window {
                queue.pop_front();
            } else {
                break;
            }
        }
        if queue.len() >= limit_per_min as usize {
            let retry_after = queue
                .front()
                .map(|&f| {
                    window
                        .saturating_sub(now.saturating_duration_since(f))
                        .as_secs()
                        .max(1)
                })
                .unwrap_or(60);
            return Err(IdentityError::RateLimited {
                retry_after_secs: retry_after,
            });
        }
        queue.push_back(now);
        Ok(())
    }
}

/// API Key / PAT 因子校验与生成工具。
#[derive(Clone)]
pub struct ApiKeyFactor {
    policy: ApiKeyPolicy,
    limiter: ApiKeyRateLimiter,
}

impl ApiKeyFactor {
    pub fn new(policy: ApiKeyPolicy) -> Self {
        Self {
            policy,
            limiter: ApiKeyRateLimiter::new(),
        }
    }

    pub fn policy(&self) -> &ApiKeyPolicy {
        &self.policy
    }

    pub fn limiter(&self) -> &ApiKeyRateLimiter {
        &self.limiter
    }

    /// 校验签发请求并生成高熵明文令牌、展示前缀与 SHA-256 `lookup_hash`。
    pub fn prepare_token(
        &self,
        label: &str,
        abilities: &[String],
        ttl: Duration,
        allowed_cidrs: &[String],
        issuance_paused_override: Option<bool>,
    ) -> Result<(SecretString, String, String, UtcTimestamp), IdentityError> {
        if !self.policy.enabled {
            return Err(IdentityError::FeatureDisabled("api_key".to_owned()));
        }
        let paused = issuance_paused_override.unwrap_or(self.policy.issuance_paused);
        if paused {
            return Err(IdentityError::FeatureDisabled(
                "api_key_issuance".to_owned(),
            ));
        }
        let trimmed_label = label.trim();
        if trimmed_label.is_empty() || trimmed_label.chars().count() > 128 {
            return Err(IdentityError::invalid_input(
                "label",
                "api key label must be 1..=128 characters",
            ));
        }
        if abilities.is_empty() {
            return Err(IdentityError::invalid_input(
                "abilities",
                "api key must specify at least one ability",
            ));
        }
        if !self.policy.allowed_abilities.is_empty() {
            for ability in abilities {
                if !self.policy.allowed_abilities.iter().any(|a| a == ability) {
                    return Err(IdentityError::invalid_input(
                        "abilities",
                        format!("ability '{ability}' is not in policy catalog"),
                    ));
                }
            }
        }
        let policy_max =
            Duration::from_secs(self.policy.max_ttl_days * 86_400).min(MAX_API_KEY_TTL);
        if ttl.is_zero() || ttl > policy_max {
            return Err(IdentityError::invalid_input(
                "ttl",
                format!(
                    "api key ttl must be 1s..={}d",
                    self.policy.max_ttl_days.min(90)
                ),
            ));
        }
        for cidr in allowed_cidrs {
            cidr.parse::<IpNet>().map_err(|_| {
                IdentityError::invalid_input("allowed_cidrs", format!("invalid CIDR: {cidr}"))
            })?;
        }
        let (raw_token, lookup_hash) = generate_opaque_token(Some(&self.policy.token_prefix))
            .map_err(IdentityError::unavailable)?;
        let prefix_len = (self.policy.token_prefix.len() + 8).min(24);
        let key_prefix = kxed_core::ExposeSecret::expose_secret(&raw_token)
            .chars()
            .take(prefix_len)
            .collect();
        let expires_at = UtcTimestamp::now().checked_add(ttl);
        Ok((raw_token, key_prefix, lookup_hash, expires_at))
    }

    /// 计算原始令牌的 `lookup_hash`。
    pub fn lookup_hash(&self, raw_token: &str) -> String {
        hash_token(raw_token.trim())
    }

    /// 校验 API Key 的 IP/CIDR 白名单与单令牌限流配额。
    pub fn enforce_access_controls(
        &self,
        credential_id: i64,
        meta: &ApiKeyMeta,
        client_ip: Option<IpAddr>,
    ) -> Result<(), IdentityError> {
        validate_api_key_cidr(&meta.allowed_cidrs, client_ip)?;
        if let Some(rpm) = meta.rate_limit_per_min {
            self.limiter.check(credential_id, rpm)?;
        }
        Ok(())
    }
}

/// 校验客户端 IP 是否命中 API Key 的可选 IP/CIDR 白名单（空白名单默认放行）。
pub fn validate_api_key_cidr(
    allowed_cidrs: &[String],
    client_ip: Option<IpAddr>,
) -> Result<(), IdentityError> {
    if allowed_cidrs.is_empty() {
        return Ok(());
    }
    let Some(ip) = client_ip else {
        return Err(IdentityError::Forbidden(
            "api key requires verified client IP for CIDR allowlist".to_owned(),
        ));
    };
    let matched = allowed_cidrs
        .iter()
        .filter_map(|raw| raw.parse::<IpNet>().ok())
        .any(|net| net.contains(&ip));
    if !matched {
        return Err(IdentityError::Forbidden(
            "client IP is not in api key CIDR allowlist".to_owned(),
        ));
    }
    Ok(())
}
