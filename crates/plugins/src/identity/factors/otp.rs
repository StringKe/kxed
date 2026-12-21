//! OTP / 魔法链接认证因子：复用 `OtpService`（若启用 `auth-otp`）并提供内置内存回退挑战状态，防双花与冷却限次。

use crate::identity::compat::{hash_token, is_constant_time_str_eq, UtcTimestamp};
use crate::identity::config::OtpRuleConfig;
use crate::identity::error::IdentityError;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// 一次性验证码 / 魔法链接业务用途域（物理隔离不同业务场景防跨用途重放）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OtpPurpose {
    Login,
    Register,
    BindIdentity,
    ResetPassword,
    ReopenAccount,
    RecentAuth,
    MagicLink,
}

impl OtpPurpose {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Login => "identity.login",
            Self::Register => "identity.register",
            Self::BindIdentity => "identity.bind",
            Self::ResetPassword => "identity.reset_password",
            Self::ReopenAccount => "identity.reopen",
            Self::RecentAuth => "identity.recent_auth",
            Self::MagicLink => "identity.magic_link",
        }
    }
}

/// 签发一次性验证码/魔法链接结果（明文仅此次返回交由业务通道发送，库/缓存仅存哈希）。
#[derive(Clone, Debug)]
pub struct OtpChallengeResult {
    pub purpose: OtpPurpose,
    pub target: String,
    pub code: String,
    pub expires_at: UtcTimestamp,
    pub cooldown_until: UtcTimestamp,
}

#[derive(Clone)]
struct StoredOtpEntry {
    code_hash: String,
    metadata: Option<String>,
    expires_at: UtcTimestamp,
    cooldown_until: UtcTimestamp,
    attempts: u32,
    max_attempts: u32,
}

/// OTP / 魔法链接统一因子：优先复用 `auth::otp::OtpService`，未接入时回退安全内存挑战表。
#[derive(Clone)]
pub struct OtpFactor {
    config: OtpRuleConfig,
    #[cfg(feature = "auth-otp")]
    otp_service: Option<crate::auth::otp::OtpService>,
    fallback: Arc<Mutex<HashMap<String, StoredOtpEntry>>>,
}

impl OtpFactor {
    pub fn new(config: OtpRuleConfig) -> Self {
        Self {
            config,
            #[cfg(feature = "auth-otp")]
            otp_service: None,
            fallback: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// 绑定框架共享 [`crate::auth::otp::OtpService`]（推荐生产多实例经共享缓存使用）。
    #[cfg(feature = "auth-otp")]
    #[must_use]
    pub fn with_otp_service(mut self, service: crate::auth::otp::OtpService) -> Self {
        self.otp_service = Some(service);
        self
    }

    pub fn config(&self) -> &OtpRuleConfig {
        &self.config
    }

    /// 在指定用途和目标（如 `scope|phone|+91...`）下签发一次性数字码或魔法链接高熵令牌。
    pub async fn issue(
        &self,
        purpose: OtpPurpose,
        target: &str,
        metadata: Option<String>,
        is_magic_link: bool,
    ) -> Result<OtpChallengeResult, IdentityError> {
        if !self.config.enabled {
            return Err(IdentityError::FeatureDisabled("otp".to_owned()));
        }
        let ttl = Duration::from_secs(self.config.ttl_secs);
        let cooldown = Duration::from_secs(self.config.cooldown_secs);

        #[cfg(feature = "auth-otp")]
        if let Some(ref svc) = self.otp_service {
            let mut opts = crate::auth::otp::OtpIssueOptions::default()
                .with_ttl(ttl)
                .with_cooldown(cooldown);
            if is_magic_link {
                opts = opts.with_format(crate::auth::otp::OtpFormat::url_token(32));
            }
            if let Some(meta) = metadata {
                opts = opts.with_metadata(serde_json::Value::String(meta));
            }
            let issued = svc
                .issue(purpose.as_str(), target, opts)
                .await
                .map_err(map_otp_error)?;
            return Ok(OtpChallengeResult {
                purpose,
                target: target.to_owned(),
                code: issued.code,
                expires_at: UtcTimestamp::from_system_time(issued.expires_at),
                cooldown_until: UtcTimestamp::from_system_time(issued.cooldown_until),
            });
        }

        let now = UtcTimestamp::now();
        let key = format!("{}:{target}", purpose.as_str());
        let mut guard = self.fallback.lock();
        if let Some(existing) = guard.get(&key) {
            if now < existing.cooldown_until {
                let wait = ((existing.cooldown_until.as_unix_micros() - now.as_unix_micros())
                    / 1_000_000)
                    .max(1) as u64;
                return Err(IdentityError::RateLimited {
                    retry_after_secs: wait,
                });
            }
        }
        let code = if is_magic_link {
            let raw = kxed_utils::crypto::random_bytes(24)
                .map_err(|err| IdentityError::unavailable(err.to_string()))?;
            const_hex::encode(raw)
        } else {
            generate_6_digit_code()?
        };
        let expires_at = now.checked_add(ttl);
        let cooldown_until = now.checked_add(cooldown);
        guard.insert(
            key,
            StoredOtpEntry {
                code_hash: hash_token(&code),
                metadata,
                expires_at,
                cooldown_until,
                attempts: 0,
                max_attempts: 5,
            },
        );
        Ok(OtpChallengeResult {
            purpose,
            target: target.to_owned(),
            code,
            expires_at,
            cooldown_until,
        })
    }

    /// 原子校验并一次性消费验证码或魔法链接，返回签发时附带的 `metadata`（如绑定 `security_stamp`）。
    pub async fn verify_and_consume(
        &self,
        purpose: OtpPurpose,
        target: &str,
        code: &str,
    ) -> Result<Option<String>, IdentityError> {
        if !self.config.enabled {
            return Err(IdentityError::FeatureDisabled("otp".to_owned()));
        }

        #[cfg(feature = "auth-otp")]
        if let Some(ref svc) = self.otp_service {
            let verified = svc
                .verify(purpose.as_str(), target, code.trim())
                .await
                .map_err(map_otp_error)?;
            return Ok(verified
                .metadata
                .and_then(|v| v.as_str().map(str::to_owned)));
        }

        let now = UtcTimestamp::now();
        let key = format!("{}:{target}", purpose.as_str());
        let mut guard = self.fallback.lock();
        let Some(entry) = guard.get_mut(&key) else {
            return Err(IdentityError::InvalidChallenge);
        };
        if now >= entry.expires_at {
            guard.remove(&key);
            return Err(IdentityError::InvalidChallenge);
        }
        let candidate_hash = hash_token(code.trim());
        if is_constant_time_str_eq(&entry.code_hash, &candidate_hash) {
            let meta = entry.metadata.clone();
            guard.remove(&key);
            return Ok(meta);
        }
        entry.attempts += 1;
        if entry.attempts >= entry.max_attempts {
            guard.remove(&key);
            return Err(IdentityError::RateLimited {
                retry_after_secs: self.config.cooldown_secs.max(60),
            });
        }
        Err(IdentityError::InvalidChallenge)
    }
}

fn generate_6_digit_code() -> Result<String, IdentityError> {
    let mut bytes = [0u8; 4];
    kxed_utils::crypto::fill_random_bytes(&mut bytes)
        .map_err(|err| IdentityError::unavailable(err.to_string()))?;
    let val = u32::from_be_bytes(bytes) % 1_000_000;
    Ok(format!("{val:06}"))
}

#[cfg(feature = "auth-otp")]
fn map_otp_error(err: crate::auth::otp::OtpError) -> IdentityError {
    use crate::auth::otp::OtpError;
    match err {
        OtpError::Cooldown { retry_after } => IdentityError::RateLimited {
            retry_after_secs: retry_after.as_secs().max(1),
        },
        OtpError::Locked => IdentityError::RateLimited {
            retry_after_secs: 60,
        },
        OtpError::NotFound | OtpError::Expired | OtpError::InvalidCode { .. } => {
            IdentityError::InvalidChallenge
        }
        OtpError::InvalidInput { reason } => IdentityError::invalid_input("otp", reason),
        OtpError::Store { message } => IdentityError::unavailable(message),
        _ => IdentityError::InvalidChallenge,
    }
}
