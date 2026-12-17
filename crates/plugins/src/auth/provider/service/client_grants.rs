use super::client_validate::secret_prefix;
use super::OAuthProviderService;
use crate::auth::provider::crypto::{generate_token, hash_secret, now_unix_secs};
use crate::auth::provider::{
    OAuthAuditKind, OAuthErrorCode, OAuthProviderError, StoredClient, StoredClientSecret,
    StoredConsent, StoredToken, StoredTokenKind,
};
use serde_json::{Map, Value};

/// 密钥轮换返回结果；新密钥明文仅此一次返回。
#[derive(Clone, Debug)]
pub struct RotatedClientSecret {
    pub secret_id: String,
    pub client_secret: String,
    pub secret_prefix: String,
    pub previous_expires_at: Option<i64>,
    pub client: StoredClient,
}

/// 按员工或整客户端吊销授权后的统计结果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RevokeGrantResult {
    pub revoked_tokens: u64,
    pub revoked_consents: u64,
    pub logout_enqueued: usize,
}

impl OAuthProviderService {
    /// 轮换机密客户端密钥：生成新主密钥（仅存哈希），旧有效密钥进入指定宽限期（0 秒则立即吊销）。
    pub async fn rotate_client_secret(
        &self,
        client_id: &str,
        grace_period_secs: u64,
    ) -> Result<RotatedClientSecret, OAuthProviderError> {
        let now = now_unix_secs()?;
        let mut client = self.store.find_client(client_id).await?.ok_or_else(|| {
            OAuthProviderError::protocol(OAuthErrorCode::InvalidClient, "unknown client_id")
        })?;
        if !client.is_confidential {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidClientMetadata,
                "only confidential clients support secret rotation",
            ));
        }
        let mut secrets = client.effective_secrets();
        let previous_expires_at = if grace_period_secs == 0 {
            for sec in &mut secrets {
                if sec.is_valid_at(now) {
                    sec.revoked_at = Some(now);
                }
            }
            None
        } else {
            let deadline = now.saturating_add(grace_period_secs as i64);
            for sec in &mut secrets {
                if sec.is_valid_at(now) {
                    sec.expires_at = Some(match sec.expires_at {
                        Some(existing) => existing.min(deadline),
                        None => deadline,
                    });
                }
            }
            Some(deadline)
        };
        let raw_secret = generate_token("kxcs_")?;
        let secret_id = generate_token("sec_")?;
        let prefix = secret_prefix(&raw_secret);
        secrets.insert(
            0,
            StoredClientSecret {
                id: secret_id.clone(),
                secret_hash: hash_secret(&raw_secret),
                prefix: prefix.clone(),
                created_at: now,
                expires_at: None,
                revoked_at: None,
                last_used_at: None,
            },
        );
        // 仅保留所有有效密钥与最近 8 条历史已吊销/过期密钥，避免记录无限膨胀。
        let mut kept = Vec::with_capacity(secrets.len());
        let mut inactive_kept = 0_usize;
        for sec in secrets {
            if sec.is_valid_at(now) {
                kept.push(sec);
            } else if inactive_kept < 8 {
                kept.push(sec);
                inactive_kept += 1;
            }
        }
        client.secrets = kept;
        client.sync_primary_secret_hash(now);
        self.store.upsert_client(client.clone()).await?;
        self.client_cache.put(client_id, Some(client.clone()));
        self.emit_audit(
            self.audit_event(OAuthAuditKind::ClientSecretRotated, now)
                .with_client_id(client_id.to_owned())
                .with_metadata("secret_id", Value::String(secret_id.clone()))
                .with_metadata("grace_period_secs", Value::from(grace_period_secs)),
        );
        Ok(RotatedClientSecret {
            secret_id,
            client_secret: raw_secret,
            secret_prefix: prefix,
            previous_expires_at,
            client,
        })
    }

    /// 提前吊销指定密钥；若它是机密客户端唯一剩余的有效密钥，则拒绝吊销以防锁死。
    pub async fn revoke_client_secret(
        &self,
        client_id: &str,
        secret_id: &str,
    ) -> Result<StoredClient, OAuthProviderError> {
        let now = now_unix_secs()?;
        let mut client = self.store.find_client(client_id).await?.ok_or_else(|| {
            OAuthProviderError::protocol(OAuthErrorCode::InvalidClient, "unknown client_id")
        })?;
        let mut secrets = client.effective_secrets();
        let remaining_others = secrets
            .iter()
            .filter(|s| s.id != secret_id && s.is_valid_at(now))
            .count();
        let Some(target) = secrets.iter_mut().find(|s| s.id == secret_id) else {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidRequest,
                "secret_id not found on client",
            ));
        };
        if target.is_valid_at(now) && client.is_confidential && remaining_others == 0 {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidRequest,
                "cannot revoke the last active secret of a confidential client; rotate first or disable client",
            ));
        }
        if target.revoked_at.is_none() {
            target.revoked_at = Some(now);
        }
        client.secrets = secrets;
        client.sync_primary_secret_hash(now);
        self.store.upsert_client(client.clone()).await?;
        self.client_cache.put(client_id, Some(client.clone()));
        self.emit_audit(
            self.audit_event(OAuthAuditKind::ClientSecretRevoked, now)
                .with_client_id(client_id.to_owned())
                .with_metadata("secret_id", Value::String(secret_id.to_owned())),
        );
        Ok(client)
    }

    /// 列出指定客户端当前的活跃令牌。
    pub async fn list_client_tokens(
        &self,
        client_id: &str,
    ) -> Result<Vec<StoredToken>, OAuthProviderError> {
        let now = now_unix_secs()?;
        self.store.list_client_tokens(client_id, now).await
    }

    /// 列出指定客户端当前的有效同意记录。
    pub async fn list_client_consents(
        &self,
        client_id: &str,
    ) -> Result<Vec<StoredConsent>, OAuthProviderError> {
        self.store.list_client_consents(client_id).await
    }

    /// 按令牌哈希吊销单条令牌（Refresh Token 连带吊销整条 `family_id` 链）。
    pub async fn revoke_token_by_hash(
        &self,
        client_id: &str,
        token_hash: &str,
    ) -> Result<u64, OAuthProviderError> {
        let now = now_unix_secs()?;
        let Some(stored) = self.store.find_token(token_hash).await? else {
            return Ok(0);
        };
        if stored.client_id != client_id {
            return Ok(0);
        }
        let count = match stored.token_kind {
            StoredTokenKind::Refresh => self.store.revoke_family(&stored.family_id, now).await?,
            StoredTokenKind::AccessJwt | StoredTokenKind::AccessOpaque => {
                u64::from(self.store.revoke_token(token_hash, now).await?)
            }
        };
        if count > 0 {
            self.emit_audit(
                self.audit_event(OAuthAuditKind::TokenRevoked, now)
                    .with_client_id(client_id.to_owned())
                    .with_metadata("revoked_tokens", Value::from(count)),
            );
        }
        Ok(count)
    }

    /// 吊销单个员工在指定客户端的全部授权与令牌，并向该客户端触发 Back-Channel Logout。
    pub async fn revoke_client_subject_grants(
        &self,
        client_id: &str,
        subject: &str,
        extra_logout_claims: Map<String, Value>,
    ) -> Result<RevokeGrantResult, OAuthProviderError> {
        let now = now_unix_secs()?;
        let client = self.store.find_client(client_id).await?.ok_or_else(|| {
            OAuthProviderError::protocol(OAuthErrorCode::InvalidClient, "unknown client_id")
        })?;
        let revoked_tokens = self
            .store
            .revoke_client_subject_tokens(client_id, subject, now)
            .await?;
        let revoked_consent = self.store.revoke_consent(subject, client_id, now).await?;
        let subjects = vec![subject.to_owned()];
        let logout_enqueued = self
            .enqueue_client_backchannel_logouts(&client, &subjects, extra_logout_claims, now)
            .await?;
        self.emit_audit(
            self.audit_event(OAuthAuditKind::ClientGrantRevoked, now)
                .with_client_id(client_id.to_owned())
                .with_subject(subject.to_owned())
                .with_metadata("revoked_tokens", Value::from(revoked_tokens))
                .with_metadata("logout_enqueued", Value::from(logout_enqueued as u64)),
        );
        Ok(RevokeGrantResult {
            revoked_tokens,
            revoked_consents: u64::from(revoked_consent),
            logout_enqueued,
        })
    }

    /// 吊销指定客户端的全部员工授权与令牌，并逐人向该客户端触发 Back-Channel Logout。
    pub async fn revoke_all_client_grants(
        &self,
        client_id: &str,
        extra_logout_claims: Map<String, Value>,
    ) -> Result<RevokeGrantResult, OAuthProviderError> {
        let now = now_unix_secs()?;
        let client = self.store.find_client(client_id).await?.ok_or_else(|| {
            OAuthProviderError::protocol(OAuthErrorCode::InvalidClient, "unknown client_id")
        })?;
        let subjects = self
            .store
            .list_client_active_subjects(client_id, now)
            .await?;
        let revoked_tokens = self.store.revoke_client_tokens(client_id, now).await?;
        let revoked_consents = self.store.revoke_client_consents(client_id, now).await?;
        let logout_enqueued = self
            .enqueue_client_backchannel_logouts(&client, &subjects, extra_logout_claims, now)
            .await?;
        self.emit_audit(
            self.audit_event(OAuthAuditKind::ClientGrantRevoked, now)
                .with_client_id(client_id.to_owned())
                .with_metadata("scope", Value::String("all".to_owned()))
                .with_metadata("revoked_tokens", Value::from(revoked_tokens))
                .with_metadata("revoked_consents", Value::from(revoked_consents))
                .with_metadata("logout_enqueued", Value::from(logout_enqueued as u64)),
        );
        Ok(RevokeGrantResult {
            revoked_tokens,
            revoked_consents,
            logout_enqueued,
        })
    }
}
