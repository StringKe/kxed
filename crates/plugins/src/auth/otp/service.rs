use crate::auth::otp::config::{MAX_MAX_ATTEMPTS, MAX_OTP_TTL, MIN_ISSUE_TTL, MIN_MAX_ATTEMPTS};
use crate::auth::otp::decision::{
    decide_issue, decide_verify, from_unix_ms, remaining_ms, to_unix_ms, ResolvedIssueOptions,
};
use crate::auth::otp::format::{
    storage_key, validate_code_input, validate_metadata, validate_purpose, validate_target,
};
use crate::auth::otp::{
    IssuedOtp, OtpConfig, OtpError, OtpFormat, OtpIssueOptions, OtpMetrics, OtpStatus, OtpStore,
    OtpStoreDecision, OtpStoreMutation, OtpVerification,
};
use std::sync::Arc;

/// 通用一次性验证码与高熵令牌服务，与 `AuthPlugin` 完全解耦。
#[derive(Clone)]
pub struct OtpService {
    store: Arc<dyn OtpStore>,
    config: OtpConfig,
    metrics: Arc<OtpMetrics>,
}

impl OtpService {
    /// 以指定存储后端与配置构造 [`OtpService`]。
    pub fn new(store: Arc<dyn OtpStore>, config: OtpConfig) -> Self {
        Self {
            store,
            config,
            metrics: Arc::new(OtpMetrics::new()),
        }
    }

    /// 返回当前生效的 `[otp]` 配置。
    pub fn config(&self) -> &OtpConfig {
        &self.config
    }

    /// 返回进程内原子计数与指标记录器。
    pub fn metrics(&self) -> &OtpMetrics {
        &self.metrics
    }

    /// 在指定 `purpose` 与 `target` 域下签发一次性验证码；冷却期内拒绝，重发覆盖旧记录并重置失败计数。
    pub async fn issue(
        &self,
        purpose: &str,
        target: &str,
        options: OtpIssueOptions,
    ) -> Result<IssuedOtp, OtpError> {
        let resolved = match self.validate_issue_inputs(purpose, target, options) {
            Ok(resolved) => resolved,
            Err(error) => {
                self.metrics.record_issue_error("invalid");
                return Err(error);
            }
        };
        let key = storage_key(purpose, target);
        let mut issued_slot: Option<IssuedOtp> = None;
        let result = self
            .store
            .transact(
                &key,
                Box::new(|existing| {
                    decide_issue(existing, purpose, target, resolved, &mut issued_slot)
                }),
            )
            .await;

        match result {
            Ok(_) => {
                self.metrics.record_issue_ok();
                issued_slot.ok_or_else(|| OtpError::Store {
                    message: "otp store completed issue without producing a record".to_owned(),
                })
            }
            Err(error @ OtpError::Cooldown { .. }) => {
                self.metrics.record_issue_cooldown();
                Err(error)
            }
            Err(error) => {
                self.metrics.record_issue_error("error");
                Err(error)
            }
        }
    }

    /// 原子校验并消费验证码；成功立即删除记录防双花，失败累加尝试并在达到上限时立刻作废。
    pub async fn verify(
        &self,
        purpose: &str,
        target: &str,
        code: &str,
    ) -> Result<OtpVerification, OtpError> {
        if let Err(error) = validate_purpose(purpose)
            .and_then(|()| validate_target(target))
            .and_then(|()| validate_code_input(code))
        {
            self.metrics.record_verify_miss("invalid");
            return Err(error);
        }

        let key = storage_key(purpose, target);
        let result = self
            .store
            .transact(
                &key,
                Box::new(|existing| decide_verify(existing, purpose, target, code)),
            )
            .await;

        match result {
            Ok(Some(record)) => {
                self.metrics.record_verify_ok();
                Ok(OtpVerification {
                    purpose: record.purpose,
                    target: record.target,
                    metadata: record.metadata,
                    issued_at: from_unix_ms(record.issued_at_ms),
                })
            }
            Ok(None) => {
                self.metrics.record_verify_miss("not_found");
                Err(OtpError::NotFound)
            }
            Err(error @ OtpError::InvalidCode { .. }) => {
                self.metrics.record_verify_invalid_code();
                Err(error)
            }
            Err(error @ OtpError::Locked) => {
                self.metrics.record_verify_lock();
                Err(error)
            }
            Err(error @ OtpError::Expired) => {
                self.metrics.record_verify_miss("expired");
                Err(error)
            }
            Err(error @ OtpError::NotFound) => {
                self.metrics.record_verify_miss("not_found");
                Err(error)
            }
            Err(error) => {
                self.metrics.record_verify_error();
                Err(error)
            }
        }
    }

    /// 主动吊销指定 `purpose` 与 `target` 下的当前验证码（幂等）。
    pub async fn revoke(&self, purpose: &str, target: &str) -> Result<(), OtpError> {
        validate_purpose(purpose)?;
        validate_target(target)?;
        let key = storage_key(purpose, target);
        let result = self
            .store
            .transact(
                &key,
                Box::new(|_| OtpStoreDecision {
                    mutation: OtpStoreMutation::Delete,
                    outcome: Ok(None),
                }),
            )
            .await;
        match result {
            Ok(_) => {
                self.metrics.record_revoke("ok");
                Ok(())
            }
            Err(error) => {
                self.metrics.record_revoke("error");
                Err(error)
            }
        }
    }

    /// 查询当前验证码的剩余有效期、失败次数与冷却状态，绝不返回明文或摘要。
    pub async fn inspect(
        &self,
        purpose: &str,
        target: &str,
    ) -> Result<Option<OtpStatus>, OtpError> {
        validate_purpose(purpose)?;
        validate_target(target)?;
        let key = storage_key(purpose, target);
        let Some(record) = self.store.load(&key).await? else {
            return Ok(None);
        };
        if record.purpose != purpose || record.target != target {
            return Ok(None);
        }
        let now_ms = to_unix_ms(kxed_core::clock::now());
        if now_ms >= record.expires_at_ms && now_ms >= record.cooldown_until_ms {
            return Ok(None);
        }
        Ok(Some(OtpStatus {
            purpose: record.purpose,
            target: record.target,
            remaining_ttl: remaining_ms(record.expires_at_ms, now_ms),
            attempts: record.attempts,
            max_attempts: record.max_attempts,
            remaining_attempts: record.max_attempts.saturating_sub(record.attempts),
            cooldown_remaining: remaining_ms(record.cooldown_until_ms, now_ms),
            issued_at: from_unix_ms(record.issued_at_ms),
            expires_at: from_unix_ms(record.expires_at_ms),
        }))
    }

    fn validate_issue_inputs(
        &self,
        purpose: &str,
        target: &str,
        options: OtpIssueOptions,
    ) -> Result<ResolvedIssueOptions, OtpError> {
        validate_purpose(purpose)?;
        validate_target(target)?;
        validate_metadata(options.metadata.as_ref())?;
        let ttl = options.ttl.unwrap_or(self.config.default_lifetime);
        if !(MIN_ISSUE_TTL..=MAX_OTP_TTL).contains(&ttl) {
            return Err(OtpError::InvalidInput {
                reason: "ttl must be between 1ms and 24h".to_owned(),
            });
        }
        let cooldown = options.cooldown.unwrap_or(self.config.default_cooldown);
        if cooldown > MAX_OTP_TTL {
            return Err(OtpError::InvalidInput {
                reason: "cooldown must not exceed 24h".to_owned(),
            });
        }
        let max_attempts = options
            .max_attempts
            .unwrap_or(self.config.default_max_attempts);
        if !(MIN_MAX_ATTEMPTS..=MAX_MAX_ATTEMPTS).contains(&max_attempts) {
            return Err(OtpError::InvalidInput {
                reason: format!(
                    "max_attempts must be between {MIN_MAX_ATTEMPTS} and {MAX_MAX_ATTEMPTS}"
                ),
            });
        }
        let format = options
            .format
            .unwrap_or_else(|| OtpFormat::numeric(self.config.default_code_len));
        format.validate()?;
        let case_insensitive = options.case_insensitive && format.allows_case_insensitive();
        Ok(ResolvedIssueOptions {
            ttl,
            cooldown,
            max_attempts,
            format,
            case_insensitive,
            metadata: options.metadata,
        })
    }
}
