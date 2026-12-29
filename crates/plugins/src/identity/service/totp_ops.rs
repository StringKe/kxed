//! TOTP 绑定与校验：`begin` / `confirm` / `verify`，含一次性恢复码的生成、激活与消费。

use super::IdentityService;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::model::{CredentialStatus, CredentialType, TotpMeta, UserCredential};
use crate::identity::types::TotpEnrollmentOutput;
use std::time::Duration;

impl IdentityService {
    /// 发起 TOTP 绑定，写入 `pending` 态密文与恢复码（默认 8 个）。
    /// 有效期取 `pending_ttl_secs`，默认 10 分钟。
    pub async fn begin_totp_enrollment(
        &self,
        user_id: i64,
        account_label: &str,
        actor: &AuditActorStamp,
    ) -> Result<TotpEnrollmentOutput, IdentityError> {
        let user = self
            .store
            .find_user_by_id(user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("user not found".to_owned()))?;
        if !user.is_operable() {
            return Err(IdentityError::Forbidden("user is not active".to_owned()));
        }
        let active_totp = self
            .store
            .list_credentials_by_user(
                user_id,
                Some(CredentialType::Totp),
                Some(CredentialStatus::Active),
            )
            .await?;
        if !active_totp.is_empty() {
            return Err(IdentityError::Conflict("totp already enabled".to_owned()));
        }

        let now = UtcTimestamp::now();
        // 清理未确认的旧 pending TOTP 与 pending 恢复码。
        for ctype in [CredentialType::Totp, CredentialType::RecoveryCode] {
            let pending = self
                .store
                .list_credentials_by_user(user_id, Some(ctype), Some(CredentialStatus::Pending))
                .await?;
            for mut old in pending {
                old.status = CredentialStatus::Revoked;
                old.revoked_at = Some(now);
                old.updated_at = now;
                self.store.update_credential(old).await?;
            }
        }

        let (secret_base32, otpauth_uri, secret_enc, recovery_pairs) =
            self.totp.generate_enrollment(user_id, account_label)?;
        let expires_at = now.checked_add(Duration::from_secs(self.totp.config().pending_ttl_secs));
        let cred_id = kxed_utils::id::next_id_i64();
        let totp_cred = UserCredential {
            id: cred_id,
            user_id,
            credential_type: CredentialType::Totp,
            label: Some("TOTP Authenticator".to_owned()),
            key_prefix: None,
            secret_hash: None,
            secret_enc: Some(secret_enc),
            public_data_json: serde_json::to_string(&TotpMeta::default()).ok(),
            status: CredentialStatus::Pending,
            is_must_rotate: false,
            active_singleton_key: None,
            lookup_hash: None,
            last_used_at: None,
            expires_at: Some(expires_at),
            revoked_at: None,
            created_at: now,
            created_by_id: actor.actor_id,
            created_by_type: actor.actor_type.clone(),
            updated_at: now,
            updated_by_id: actor.actor_id,
            updated_by_type: actor.actor_type.clone(),
            deleted_at: None,
            deleted_by_id: None,
            deleted_by_type: None,
        };
        self.store.insert_credential(totp_cred).await?;

        let mut plain_codes = Vec::with_capacity(recovery_pairs.len());
        for (plain, digest) in recovery_pairs {
            plain_codes.push(plain);
            self.store
                .insert_credential(UserCredential {
                    id: kxed_utils::id::next_id_i64(),
                    user_id,
                    credential_type: CredentialType::RecoveryCode,
                    label: None,
                    key_prefix: None,
                    secret_hash: Some(digest),
                    secret_enc: None,
                    public_data_json: None,
                    status: CredentialStatus::Pending,
                    is_must_rotate: false,
                    active_singleton_key: None,
                    lookup_hash: None,
                    last_used_at: None,
                    expires_at: Some(expires_at),
                    revoked_at: None,
                    created_at: now,
                    created_by_id: actor.actor_id,
                    created_by_type: actor.actor_type.clone(),
                    updated_at: now,
                    updated_by_id: actor.actor_id,
                    updated_by_type: actor.actor_type.clone(),
                    deleted_at: None,
                    deleted_by_id: None,
                    deleted_by_type: None,
                })
                .await?;
        }
        Ok(TotpEnrollmentOutput {
            credential_id: cred_id,
            secret_base32,
            otpauth_uri,
            recovery_codes: plain_codes,
            expires_at,
        })
    }

    /// 校验首个 6 位验证码确认启用 TOTP，推进 `last_step`、激活恢复码并轮换 `security_stamp`。
    pub async fn confirm_totp_enrollment(
        &self,
        user_id: i64,
        code: &str,
        actor: &AuditActorStamp,
    ) -> Result<(), IdentityError> {
        self.rate_limiter
            .check_login_attempt(None, "totp", Some(user_id))?;
        let now = UtcTimestamp::now();
        let pending = self
            .store
            .list_credentials_by_user(
                user_id,
                Some(CredentialType::Totp),
                Some(CredentialStatus::Pending),
            )
            .await?;
        let Some(mut cred) = pending.into_iter().next() else {
            return Err(IdentityError::InvalidChallenge);
        };
        if cred.expires_at.is_some_and(|exp| now >= exp) {
            return Err(IdentityError::InvalidChallenge);
        }
        let secret_enc = cred
            .secret_enc
            .as_deref()
            .ok_or_else(|| IdentityError::Configuration("missing totp secret_enc".to_owned()))?;
        let Some(step) =
            self.totp
                .verify_code(user_id, secret_enc, code, now.as_unix_secs(), None)?
        else {
            self.rate_limiter.record_user_failure(user_id);
            return Err(IdentityError::InvalidChallenge);
        };
        cred.status = CredentialStatus::Active;
        cred.active_singleton_key =
            UserCredential::make_singleton_key(user_id, CredentialType::Totp);
        cred.expires_at = None;
        cred.public_data_json = serde_json::to_string(&TotpMeta {
            last_step: Some(step),
        })
        .ok();
        cred.last_used_at = Some(now);
        cred.updated_at = now;
        cred.updated_by_id = actor.actor_id;
        cred.updated_by_type = actor.actor_type.clone();
        self.store.update_credential(cred).await?;
        self.rate_limiter.clear_user_failures(user_id);

        let pending_codes = self
            .store
            .list_credentials_by_user(
                user_id,
                Some(CredentialType::RecoveryCode),
                Some(CredentialStatus::Pending),
            )
            .await?;
        for mut rc in pending_codes {
            rc.status = CredentialStatus::Active;
            rc.expires_at = None;
            rc.updated_at = now;
            self.store.update_credential(rc).await?;
        }
        self.rotate_stamp_on_mfa_change(user_id, None, "mfa_enabled", actor)
            .await
    }

    pub(super) async fn verify_totp_for_user(
        &self,
        user_id: i64,
        code: &str,
    ) -> Result<(), IdentityError> {
        let now = UtcTimestamp::now();
        let active = self
            .store
            .list_credentials_by_user(
                user_id,
                Some(CredentialType::Totp),
                Some(CredentialStatus::Active),
            )
            .await?;
        let Some(mut cred) = active.into_iter().next() else {
            return Err(IdentityError::InvalidChallenge);
        };
        let secret_enc = cred
            .secret_enc
            .as_deref()
            .ok_or_else(|| IdentityError::Configuration("missing totp secret_enc".to_owned()))?;
        let mut meta: TotpMeta = cred
            .public_data_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        let Some(step) = self.totp.verify_code(
            user_id,
            secret_enc,
            code,
            now.as_unix_secs(),
            meta.last_step,
        )?
        else {
            self.rate_limiter.record_user_failure(user_id);
            return Err(IdentityError::InvalidChallenge);
        };
        meta.last_step = Some(step);
        cred.public_data_json = serde_json::to_string(&meta).ok();
        cred.last_used_at = Some(now);
        cred.updated_at = now;
        self.store.update_credential(cred).await?;
        self.rate_limiter.clear_user_failures(user_id);
        Ok(())
    }

    /// 校验 6 位 TOTP（推进 `last_step` 防重放）或一次性消费恢复码（`active -> consumed`）。
    /// 账户退避期内两种码都不校验，返回 `RateLimited`。
    pub async fn verify_totp_or_recovery_for_user(
        &self,
        user_id: i64,
        code: &str,
    ) -> Result<(), IdentityError> {
        self.rate_limiter
            .check_login_attempt(None, "totp", Some(user_id))?;
        let trimmed = code.trim();
        let is_six_digits = trimmed.len() == 6 && trimmed.bytes().all(|b| b.is_ascii_digit());
        if is_six_digits {
            return self.verify_totp_for_user(user_id, trimmed).await;
        }

        let now = UtcTimestamp::now();
        let codes = self
            .store
            .list_credentials_by_user(
                user_id,
                Some(CredentialType::RecoveryCode),
                Some(CredentialStatus::Active),
            )
            .await?;
        for mut rc in codes {
            if rc
                .secret_hash
                .as_deref()
                .is_some_and(|stored| self.totp.matches_recovery(trimmed, stored))
            {
                rc.status = CredentialStatus::Consumed;
                rc.last_used_at = Some(now);
                rc.updated_at = now;
                self.store.update_credential(rc).await?;
                self.rate_limiter.clear_user_failures(user_id);
                return Ok(());
            }
        }
        self.rate_limiter.record_user_failure(user_id);
        Err(IdentityError::InvalidChallenge)
    }
}
