//! PAT / API Key（支持 `service` 机器主体、双密钥零停机轮换、IP/CIDR 与单令牌限流）与提现 PIN 编排。

use super::IdentityService;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::model::{ApiKeyMeta, CredentialStatus, CredentialType, UserCredential};
use crate::identity::store::is_tenant_active;
use crate::identity::types::{IssueApiKeyRequest, IssuedApiKey, VerifiedApiKey};
use kxed_core::SecretString;
use std::net::IpAddr;

impl IdentityService {
    /// 签发个人 PAT 或 `service` 机器主体 API Key（支持双密钥重叠期零停机轮换）。
    pub async fn issue_api_key(
        &self,
        req: IssueApiKeyRequest,
    ) -> Result<IssuedApiKey, IdentityError> {
        let user = self
            .store
            .find_user_by_id(req.user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("user not found".to_owned()))?;
        if !user.is_operable() {
            return Err(IdentityError::Forbidden("user is not active".to_owned()));
        }
        let active_keys = self
            .store
            .list_credentials_by_user(
                req.user_id,
                Some(CredentialType::ApiKey),
                Some(CredentialStatus::Active),
            )
            .await?;
        if active_keys.len() >= self.api_key.policy().max_active_per_user {
            return Err(IdentityError::Conflict(
                "max active api keys per user reached".to_owned(),
            ));
        }
        let paused_override = self.runtime_overrides().api_key_issuance_paused;
        let (raw_token, key_prefix, lookup_hash, expires_at) = self.api_key.prepare_token(
            &req.label,
            &req.abilities,
            req.ttl,
            &req.allowed_cidrs,
            paused_override,
        )?;
        let meta = ApiKeyMeta {
            abilities: req.abilities,
            tenant_id: req.tenant_id,
            allowed_cidrs: req.allowed_cidrs,
            rate_limit_per_min: req.rate_limit_per_min,
            on_behalf_of_allowed: req.on_behalf_of_allowed.then_some(true),
        };
        let now = UtcTimestamp::now();
        let cred = UserCredential {
            id: kxed_utils::id::next_id_i64(),
            user_id: req.user_id,
            credential_type: CredentialType::ApiKey,
            label: Some(req.label.trim().to_owned()),
            key_prefix: Some(key_prefix),
            secret_hash: Some(lookup_hash.clone()),
            secret_enc: None,
            public_data_json: serde_json::to_string(&meta).ok(),
            status: CredentialStatus::Active,
            is_must_rotate: false,
            active_singleton_key: None,
            lookup_hash: Some(lookup_hash),
            last_used_at: None,
            expires_at: Some(expires_at),
            revoked_at: None,
            created_at: now,
            created_by_id: req.actor.actor_id,
            created_by_type: req.actor.actor_type.clone(),
            updated_at: now,
            updated_by_id: req.actor.actor_id,
            updated_by_type: req.actor.actor_type.clone(),
            deleted_at: None,
            deleted_by_id: None,
            deleted_by_type: None,
        };
        let inserted = self.store.insert_credential(cred).await?;
        // 签发期间发生的停用或紧急吊销扫不到还没落库的 key，落库后按安全戳补查。
        let unchanged = self
            .store
            .find_user_by_id(user.id)
            .await?
            .is_some_and(|now| now.is_operable() && now.security_stamp == user.security_stamp);
        if !unchanged {
            self.revoke_api_key(user.id, inserted.id, &req.actor)
                .await?;
            return Err(IdentityError::Conflict(
                "account credentials were revoked while the api key was being issued".to_owned(),
            ));
        }
        Ok(IssuedApiKey {
            raw_token,
            credential: inserted,
        })
    }

    /// 核验 PAT / API Key：校验存在性、过期、主体活性、租户活性、可选 IP/CIDR 白名单与单令牌限流。
    pub async fn verify_api_key(
        &self,
        raw_token: &str,
        client_ip: Option<IpAddr>,
    ) -> Result<VerifiedApiKey, IdentityError> {
        let lookup_hash = self.api_key.lookup_hash(raw_token);
        let Some(cred) = self
            .store
            .find_credential_by_lookup(CredentialType::ApiKey, &lookup_hash)
            .await?
        else {
            return Err(IdentityError::Unauthenticated("invalid api key".to_owned()));
        };
        let now = UtcTimestamp::now();
        if cred.status != CredentialStatus::Active || cred.deleted_at.is_some() {
            return Err(IdentityError::Unauthenticated("api key revoked".to_owned()));
        }
        if cred.expires_at.is_some_and(|exp| now >= exp) {
            return Err(IdentityError::AuthenticationExpired);
        }
        let user = self
            .store
            .find_user_by_id(cred.user_id)
            .await?
            .ok_or_else(|| IdentityError::Unauthenticated("user not found".to_owned()))?;
        if !user.is_operable() {
            return Err(IdentityError::Unauthenticated("user inactive".to_owned()));
        }
        let meta: ApiKeyMeta = cred
            .public_data_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        if let Some(ref tid) = meta.tenant_id
            && let Some(tenant) = self.store.find_tenant(tid).await?
            && !is_tenant_active(&tenant)
        {
            return Err(IdentityError::TenantSuspended);
        }
        self.api_key
            .enforce_access_controls(cred.id, &meta, client_ip)?;
        Ok(VerifiedApiKey {
            user,
            credential: cred,
            abilities: meta.abilities,
            tenant_id: meta.tenant_id,
            on_behalf_of_allowed: meta.on_behalf_of_allowed.unwrap_or(false),
        })
    }

    /// 吊销用户单把 PAT / API Key（清空 `lookup_hash`）。
    pub async fn revoke_api_key(
        &self,
        user_id: i64,
        credential_id: i64,
        actor: &AuditActorStamp,
    ) -> Result<bool, IdentityError> {
        let Some(mut cred) = self.store.find_credential_by_id(credential_id).await? else {
            return Ok(false);
        };
        if cred.user_id != user_id
            || cred.credential_type != CredentialType::ApiKey
            || cred.status != CredentialStatus::Active
        {
            return Ok(false);
        }
        let now = UtcTimestamp::now();
        cred.status = CredentialStatus::Revoked;
        cred.revoked_at = Some(now);
        cred.lookup_hash = None;
        cred.updated_at = now;
        cred.updated_by_id = actor.actor_id;
        cred.updated_by_type = actor.actor_type.clone();
        self.store.update_credential(cred).await?;
        Ok(true)
    }

    /// 设置或修改提现 PIN（独立 Argon2id 哈希，单实例唯一占位键，`lookup_hash = NULL`）。
    pub async fn set_withdrawal_pin(
        &self,
        user_id: i64,
        pin: &SecretString,
        actor: &AuditActorStamp,
    ) -> Result<(), IdentityError> {
        let hash = self.password.hash_withdrawal_pin(pin)?;
        let now = UtcTimestamp::now();
        let existing = self
            .store
            .list_credentials_by_user(
                user_id,
                Some(CredentialType::WithdrawalPin),
                Some(CredentialStatus::Active),
            )
            .await?;
        for mut old in existing {
            old.status = CredentialStatus::Revoked;
            old.active_singleton_key = None;
            old.revoked_at = Some(now);
            old.updated_at = now;
            self.store.update_credential(old).await?;
        }
        self.store
            .insert_credential(UserCredential {
                id: kxed_utils::id::next_id_i64(),
                user_id,
                credential_type: CredentialType::WithdrawalPin,
                label: Some("Withdrawal PIN".to_owned()),
                key_prefix: None,
                secret_hash: Some(hash),
                secret_enc: None,
                public_data_json: None,
                status: CredentialStatus::Active,
                is_must_rotate: false,
                active_singleton_key: UserCredential::make_singleton_key(
                    user_id,
                    CredentialType::WithdrawalPin,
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

    /// 核对提现 PIN：连续输错 `withdrawal_pin.max_failures` 次后按登录的阶梯退避，期间返回 `RateLimited`；验对清零。
    /// 失败数只在本进程内累计，多实例下可试次数按实例数放大。
    pub async fn verify_withdrawal_pin(
        &self,
        user_id: i64,
        pin: &SecretString,
    ) -> Result<bool, IdentityError> {
        let active = self
            .store
            .list_credentials_by_user(
                user_id,
                Some(CredentialType::WithdrawalPin),
                Some(CredentialStatus::Active),
            )
            .await?;
        // 查存储在前：存储出错不占用试错次数。
        let limited = self
            .rate_limiter
            .begin_pin_attempt(user_id, self.password.pin_policy().max_failures)?;
        let result = self
            .password
            .verify_withdrawal_pin(pin, active.first().and_then(|c| c.secret_hash.as_deref()));
        if !matches!(result, Ok(false)) {
            self.rate_limiter.clear_pin_failures(user_id);
        } else if limited {
            tracing::warn!(user_id, "identity withdrawal pin backoff reached the limit");
        }
        result
    }
}
