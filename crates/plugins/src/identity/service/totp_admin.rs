//! TOTP 运维与恢复码管理：重签恢复码、停用/重置 TOTP、导入原始密钥与 `rekey-secrets` 分批重加密。

use super::IdentityService;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp, generate_security_stamp};
use crate::identity::error::IdentityError;
use crate::identity::events::IdentityEvent;
use crate::identity::model::{CredentialStatus, CredentialType, TotpMeta, UserCredential};
use crate::identity::types::RekeyReport;

impl IdentityService {
    /// 停用或管理员重置 TOTP：吊销 TOTP 与全部恢复码、轮换安全戳并强退其他会话。
    pub async fn reset_totp(
        &self,
        user_id: i64,
        keep_session_id: Option<i64>,
        actor: &AuditActorStamp,
    ) -> Result<(), IdentityError> {
        let now = UtcTimestamp::now();
        for ctype in [CredentialType::Totp, CredentialType::RecoveryCode] {
            let list = self
                .store
                .list_credentials_by_user(user_id, Some(ctype), None)
                .await?;
            for mut cred in list {
                if cred.status != CredentialStatus::Revoked {
                    cred.status = CredentialStatus::Revoked;
                    cred.active_singleton_key = None;
                    cred.secret_enc = None;
                    cred.secret_hash = None;
                    cred.revoked_at = Some(now);
                    cred.updated_at = now;
                    cred.updated_by_id = actor.actor_id;
                    cred.updated_by_type = actor.actor_type.clone();
                    self.store.update_credential(cred).await?;
                }
            }
        }
        self.rotate_stamp_on_mfa_change(user_id, keep_session_id, "mfa_changed", actor)
            .await
    }

    /// 校验当前 6 位 TOTP 码后重新签发一批一次性恢复码。
    pub async fn regenerate_recovery_codes(
        &self,
        user_id: i64,
        totp_code: &str,
        actor: &AuditActorStamp,
    ) -> Result<Vec<String>, IdentityError> {
        self.rate_limiter
            .check_login_attempt(None, "totp", Some(user_id))?;
        self.verify_totp_for_user(user_id, totp_code).await?;
        let now = UtcTimestamp::now();
        let existing = self
            .store
            .list_credentials_by_user(
                user_id,
                Some(CredentialType::RecoveryCode),
                Some(CredentialStatus::Active),
            )
            .await?;
        for mut old in existing {
            old.status = CredentialStatus::Revoked;
            old.revoked_at = Some(now);
            old.updated_at = now;
            self.store.update_credential(old).await?;
        }
        let pairs = self.totp.generate_recovery_codes()?;
        let mut out = Vec::with_capacity(pairs.len());
        for (plain, digest) in pairs {
            out.push(plain);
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
                    status: CredentialStatus::Active,
                    is_must_rotate: false,
                    active_singleton_key: None,
                    lookup_hash: None,
                    last_used_at: None,
                    expires_at: None,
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
        Ok(out)
    }

    /// 迁入已有 20 字节 TOTP 原始密钥并轮换安全戳（适配存量迁移与 Fly `import_totp`）。
    pub async fn import_totp_secret(
        &self,
        user_id: i64,
        raw_secret: &[u8],
        actor: &AuditActorStamp,
    ) -> Result<(), IdentityError> {
        self.reset_totp(user_id, None, actor).await?;
        let secret_enc = self.totp.encrypt_raw_bytes(user_id, raw_secret)?;
        let now = UtcTimestamp::now();
        self.store
            .insert_credential(UserCredential {
                id: kxed_utils::id::next_id_i64(),
                user_id,
                credential_type: CredentialType::Totp,
                label: Some("Imported TOTP".to_owned()),
                key_prefix: None,
                secret_hash: None,
                secret_enc: Some(secret_enc),
                public_data_json: serde_json::to_string(&TotpMeta::default()).ok(),
                status: CredentialStatus::Active,
                is_must_rotate: false,
                active_singleton_key: UserCredential::make_singleton_key(
                    user_id,
                    CredentialType::Totp,
                ),
                lookup_hash: None,
                last_used_at: None,
                expires_at: None,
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
        Ok(())
    }

    /// 分批使用当前主密钥重加密全部仍由旧密钥加密的 `secret_enc`（幂等，用于安全下线旧密钥）。
    pub async fn rekey_encrypted_secrets(
        &self,
        batch_size: u64,
        actor: &AuditActorStamp,
    ) -> Result<RekeyReport, IdentityError> {
        let mut report = RekeyReport::default();
        let mut after_id = 0i64;
        loop {
            let batch = self
                .store
                .list_active_encrypted_credentials(after_id, batch_size.max(1))
                .await?;
            if batch.is_empty() {
                break;
            }
            for mut cred in batch {
                after_id = cred.id;
                let Some(ref enc) = cred.secret_enc else {
                    report.skipped += 1;
                    continue;
                };
                match self.totp.rekey_if_needed(cred.user_id, enc) {
                    Ok(None) => report.skipped += 1,
                    Ok(Some(new_enc)) => {
                        cred.secret_enc = Some(new_enc);
                        cred.updated_at = UtcTimestamp::now();
                        cred.updated_by_id = actor.actor_id;
                        cred.updated_by_type = actor.actor_type.clone();
                        self.store.update_credential(cred).await?;
                        report.rekeyed += 1;
                    }
                    Err(_) => report.unreadable += 1,
                }
            }
        }
        Ok(report)
    }

    pub(crate) async fn rotate_stamp_on_mfa_change(
        &self,
        user_id: i64,
        keep_session_id: Option<i64>,
        reason: &str,
        actor: &AuditActorStamp,
    ) -> Result<(), IdentityError> {
        let mut user = self
            .store
            .find_user_by_id(user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("user not found".to_owned()))?;
        let now = UtcTimestamp::now();
        user.security_stamp = generate_security_stamp().map_err(IdentityError::unavailable)?;
        user.revoked_before_at = Some(now);
        user.updated_at = now;
        user.updated_by_id = actor.actor_id;
        user.updated_by_type = actor.actor_type.clone();
        let updated = self.store.update_user(user).await?;
        let _ = self
            .store
            .revoke_user_sessions(user_id, None, keep_session_id, reason, now)
            .await?;
        self.events.emit(&IdentityEvent::CredentialChanged {
            realm_id: updated.realm_id.clone(),
            user_id,
            credential_type: CredentialType::Totp,
            action: reason.to_owned(),
            occurred_at: now,
        });
        self.events.emit(&IdentityEvent::SessionRevoked {
            realm_id: updated.realm_id,
            user_id,
            session_id: None,
            reason: reason.to_owned(),
            occurred_at: now,
        });
        Ok(())
    }
}
