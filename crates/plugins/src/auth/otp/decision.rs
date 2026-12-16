use crate::auth::otp::format::{generate_salt, hash_code, validate_code_input, verify_code_hash};
use crate::auth::otp::{
    IssuedOtp, OtpError, OtpFormat, OtpRecord, OtpStoreDecision, OtpStoreMutation,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(crate) struct ResolvedIssueOptions {
    pub(crate) ttl: Duration,
    pub(crate) cooldown: Duration,
    pub(crate) max_attempts: u32,
    pub(crate) format: OtpFormat,
    pub(crate) case_insensitive: bool,
    pub(crate) metadata: Option<serde_json::Value>,
}

pub(crate) fn decide_issue(
    existing: Option<OtpRecord>,
    purpose: &str,
    target: &str,
    options: ResolvedIssueOptions,
    issued_slot: &mut Option<IssuedOtp>,
) -> OtpStoreDecision {
    let now_ms = to_unix_ms(kxed_core::clock::now());
    if let Some(record) = existing {
        if record.purpose == purpose && record.target == target && now_ms < record.cooldown_until_ms
        {
            return OtpStoreDecision {
                mutation: OtpStoreMutation::Keep,
                outcome: Err(OtpError::Cooldown {
                    retry_after: remaining_ms(record.cooldown_until_ms, now_ms),
                }),
            };
        }
    }
    let code = match options.format.generate() {
        Ok(code) => code,
        Err(error) => {
            return OtpStoreDecision {
                mutation: OtpStoreMutation::Keep,
                outcome: Err(error),
            };
        }
    };
    let salt = match generate_salt() {
        Ok(salt) => salt,
        Err(error) => {
            return OtpStoreDecision {
                mutation: OtpStoreMutation::Keep,
                outcome: Err(error),
            };
        }
    };
    let code_hash = hash_code(purpose, target, &salt, &code, options.case_insensitive);
    let expires_at_ms = now_ms.saturating_add(duration_to_ms(options.ttl));
    let cooldown_until_ms = now_ms.saturating_add(duration_to_ms(options.cooldown));
    // 存储存活期取有效期与冷却期的较大值，防止短 TTL 提前淘汰记录绕过长冷却限制。
    let storage_ttl = options.ttl.max(options.cooldown);
    let record = OtpRecord {
        purpose: purpose.to_owned(),
        target: target.to_owned(),
        code_hash,
        salt,
        case_insensitive: options.case_insensitive,
        attempts: 0,
        max_attempts: options.max_attempts,
        metadata: options.metadata,
        issued_at_ms: now_ms,
        expires_at_ms,
        cooldown_until_ms,
    };
    *issued_slot = Some(IssuedOtp {
        code,
        purpose: purpose.to_owned(),
        target: target.to_owned(),
        issued_at: from_unix_ms(now_ms),
        expires_at: from_unix_ms(expires_at_ms),
        cooldown_until: from_unix_ms(cooldown_until_ms),
        max_attempts: options.max_attempts,
    });
    OtpStoreDecision {
        mutation: OtpStoreMutation::Save {
            record,
            ttl: storage_ttl,
        },
        outcome: Ok(None),
    }
}

pub(crate) fn decide_verify(
    existing: Option<OtpRecord>,
    purpose: &str,
    target: &str,
    code: &str,
) -> OtpStoreDecision {
    let Some(mut record) = existing else {
        return OtpStoreDecision {
            mutation: OtpStoreMutation::Keep,
            outcome: Err(OtpError::NotFound),
        };
    };
    if record.purpose != purpose || record.target != target {
        return OtpStoreDecision {
            mutation: OtpStoreMutation::Keep,
            outcome: Err(OtpError::NotFound),
        };
    }
    let now_ms = to_unix_ms(kxed_core::clock::now());
    if record.attempts >= record.max_attempts {
        let mutation = if now_ms >= record.cooldown_until_ms {
            OtpStoreMutation::Delete
        } else {
            OtpStoreMutation::Keep
        };
        return OtpStoreDecision {
            mutation,
            outcome: Err(OtpError::NotFound),
        };
    }
    if now_ms >= record.expires_at_ms {
        let mutation = if now_ms >= record.cooldown_until_ms {
            OtpStoreMutation::Delete
        } else {
            OtpStoreMutation::Keep
        };
        return OtpStoreDecision {
            mutation,
            outcome: Err(OtpError::Expired),
        };
    }
    if validate_code_input(code).is_ok()
        && verify_code_hash(
            &record.code_hash,
            purpose,
            target,
            &record.salt,
            code,
            record.case_insensitive,
        )
    {
        return OtpStoreDecision {
            mutation: OtpStoreMutation::Delete,
            outcome: Ok(Some(record)),
        };
    }
    record.attempts = record.attempts.saturating_add(1);
    if record.attempts >= record.max_attempts {
        // 锁定时立即作废原码，但在冷却期内保留记录以防通过刷错绕过重发冷却。
        if now_ms < record.cooldown_until_ms {
            record.code_hash.clear();
            record.salt.clear();
            record.expires_at_ms = now_ms;
            let ttl = remaining_ms(record.cooldown_until_ms, now_ms).max(Duration::from_millis(1));
            return OtpStoreDecision {
                mutation: OtpStoreMutation::Save { record, ttl },
                outcome: Err(OtpError::Locked),
            };
        }
        return OtpStoreDecision {
            mutation: OtpStoreMutation::Delete,
            outcome: Err(OtpError::Locked),
        };
    }
    let remaining_attempts = record.max_attempts - record.attempts;
    let remaining_storage_ms = record
        .expires_at_ms
        .max(record.cooldown_until_ms)
        .saturating_sub(now_ms)
        .max(1) as u64;
    OtpStoreDecision {
        mutation: OtpStoreMutation::Save {
            record,
            ttl: Duration::from_millis(remaining_storage_ms),
        },
        outcome: Err(OtpError::InvalidCode { remaining_attempts }),
    }
}

pub(crate) fn duration_to_ms(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

pub(crate) fn remaining_ms(until_ms: i64, now_ms: i64) -> Duration {
    Duration::from_millis(until_ms.saturating_sub(now_ms).max(0) as u64)
}

pub(crate) fn to_unix_ms(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(since) => i64::try_from(since.as_millis()).unwrap_or(i64::MAX),
        Err(before) => -i64::try_from(before.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

pub(crate) fn from_unix_ms(ms: i64) -> SystemTime {
    if ms >= 0 {
        UNIX_EPOCH + Duration::from_millis(ms as u64)
    } else {
        UNIX_EPOCH - Duration::from_millis(ms.unsigned_abs())
    }
}
