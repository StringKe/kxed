use super::{unavailable, CAS_ATTEMPTS, REPLAY_RETENTION_SECS};
use crate::auth::provider::{
    AuthCodeConsumeResult, OAuthProviderError, RefreshConsumeResult, StoredAuthCode, StoredToken,
    StoredTokenKind,
};
use crate::redis::fred::prelude::{KeysInterface, SetsInterface};
use std::collections::BTreeSet;

impl super::RedisOAuthProviderStore {
    pub(super) async fn save_auth_code_inner(
        &self,
        code: StoredAuthCode,
    ) -> Result<(), OAuthProviderError> {
        let ttl = code
            .expires_at
            .saturating_sub(code.auth_time)
            .max(60)
            .saturating_add(REPLAY_RETENTION_SECS);
        self.set_json(&self.auth_code_key(&code.code_hash), &code, Some(ttl))
            .await?;
        let sub_key = self.subject_clients_key(&code.subject);
        let _: i64 = self
            .pool
            .sadd(&sub_key, &code.client_id)
            .await
            .map_err(unavailable)?;
        if let Some(sid) = &code.sid {
            let sid_key = self.sid_clients_key(&code.subject, sid);
            let _: i64 = self
                .pool
                .sadd(&sid_key, &code.client_id)
                .await
                .map_err(unavailable)?;
        }
        Ok(())
    }

    pub(super) async fn consume_auth_code_inner(
        &self,
        code_hash: &str,
        now: i64,
    ) -> Result<AuthCodeConsumeResult, OAuthProviderError> {
        let key = self.auth_code_key(code_hash);
        for _ in 0..CAS_ATTEMPTS {
            let Some((raw, mut code)) = self.get_json::<StoredAuthCode>(&key).await? else {
                return Ok(AuthCodeConsumeResult::NotFound);
            };
            if code.consumed_at.is_some() {
                let _ = self
                    .revoke_index(&self.grant_key(&code.grant_id), now)
                    .await?;
                return Ok(AuthCodeConsumeResult::Replayed {
                    grant_id: code.grant_id,
                    client_id: code.client_id,
                    subject: code.subject,
                });
            }
            if code.expires_at <= now {
                return Ok(AuthCodeConsumeResult::Expired);
            }
            code.consumed_at = Some(now);
            let next = serde_json::to_string(&code)
                .map_err(|err| OAuthProviderError::internal(err.to_string()))?;
            if self
                .cas_replace(&key, &raw, &next, REPLAY_RETENTION_SECS)
                .await?
            {
                return Ok(AuthCodeConsumeResult::Consumed(Box::new(code)));
            }
        }
        Err(OAuthProviderError::storage_unavailable(
            "redis CAS conflict consuming auth code",
        ))
    }

    pub(super) async fn save_token_inner(
        &self,
        token: StoredToken,
    ) -> Result<(), OAuthProviderError> {
        let ttl = token
            .expires_at
            .saturating_sub(token.issued_at)
            .max(60)
            .saturating_add(REPLAY_RETENTION_SECS);
        self.set_json(&self.token_key(&token.token_hash), &token, Some(ttl))
            .await?;
        let index_keys = [
            self.grant_key(&token.grant_id),
            self.family_key(&token.family_id),
            self.client_tokens_key(&token.client_id),
        ];
        for idx in index_keys {
            let _: i64 = self
                .pool
                .sadd(&idx, &token.token_hash)
                .await
                .map_err(unavailable)?;
            let _: bool = self
                .pool
                .expire(&idx, ttl, None)
                .await
                .map_err(unavailable)?;
        }
        if let Some(sub) = &token.subject {
            let _: i64 = self
                .pool
                .sadd(self.subject_clients_key(sub), &token.client_id)
                .await
                .map_err(unavailable)?;
            if let Some(sid) = &token.sid {
                let _: i64 = self
                    .pool
                    .sadd(self.sid_clients_key(sub, sid), &token.client_id)
                    .await
                    .map_err(unavailable)?;
            }
        }
        Ok(())
    }

    pub(super) async fn consume_refresh_inner(
        &self,
        token_hash: &str,
        now: i64,
    ) -> Result<RefreshConsumeResult, OAuthProviderError> {
        let key = self.token_key(token_hash);
        for _ in 0..CAS_ATTEMPTS {
            let Some((raw, mut token)) = self.get_json::<StoredToken>(&key).await? else {
                return Ok(RefreshConsumeResult::NotFound);
            };
            if token.token_kind != StoredTokenKind::Refresh {
                return Ok(RefreshConsumeResult::NotFound);
            }
            if token.consumed_at.is_some() {
                let _ = self
                    .revoke_index(&self.family_key(&token.family_id), now)
                    .await?;
                return Ok(RefreshConsumeResult::Replayed {
                    family_id: token.family_id,
                    client_id: token.client_id,
                    subject: token.subject,
                });
            }
            if token.revoked_at.is_some() {
                return Ok(RefreshConsumeResult::Revoked);
            }
            if token.expires_at <= now {
                return Ok(RefreshConsumeResult::Expired);
            }
            token.consumed_at = Some(now);
            let next = serde_json::to_string(&token)
                .map_err(|err| OAuthProviderError::internal(err.to_string()))?;
            let ttl = token
                .expires_at
                .saturating_sub(now)
                .max(REPLAY_RETENTION_SECS);
            if self.cas_replace(&key, &raw, &next, ttl).await? {
                return Ok(RefreshConsumeResult::Consumed(Box::new(token)));
            }
        }
        Err(OAuthProviderError::storage_unavailable(
            "redis CAS conflict rotating refresh token",
        ))
    }

    pub(super) async fn revoke_index(
        &self,
        index_key: &str,
        now: i64,
    ) -> Result<u64, OAuthProviderError> {
        let members: Vec<String> = self.pool.smembers(index_key).await.map_err(unavailable)?;
        if members.is_empty() {
            return Ok(0);
        }
        let keys: Vec<String> = members.iter().map(|h| self.token_key(h)).collect();
        let loaded = self.mget_json::<StoredToken>(&keys).await?;
        let mut join_set = tokio::task::JoinSet::new();
        for (hash, item) in members.into_iter().zip(loaded) {
            if item.is_some_and(|(_, tok)| tok.revoked_at.is_none()) {
                let store = self.clone();
                join_set.spawn(async move { store.revoke_token_inner(&hash, now).await });
            }
        }
        let mut count = 0_u64;
        while let Some(res) = join_set.join_next().await {
            if res.map_err(|err| OAuthProviderError::storage_unavailable(err.to_string()))?? {
                count += 1;
            }
        }
        Ok(count)
    }

    pub(super) async fn revoke_token_inner(
        &self,
        token_hash: &str,
        now: i64,
    ) -> Result<bool, OAuthProviderError> {
        let key = self.token_key(token_hash);
        for _ in 0..CAS_ATTEMPTS {
            let Some((raw, mut token)) = self.get_json::<StoredToken>(&key).await? else {
                return Ok(false);
            };
            if token.revoked_at.is_some() {
                return Ok(false);
            }
            token.revoked_at = Some(now);
            let next = serde_json::to_string(&token)
                .map_err(|err| OAuthProviderError::internal(err.to_string()))?;
            let ttl = token
                .expires_at
                .saturating_sub(now)
                .max(REPLAY_RETENTION_SECS);
            if self.cas_replace(&key, &raw, &next, ttl).await? {
                return Ok(true);
            }
        }
        Err(OAuthProviderError::storage_unavailable(
            "redis CAS conflict revoking token",
        ))
    }

    pub(super) async fn active_clients_inner(
        &self,
        subject: &str,
        sid: Option<&str>,
    ) -> Result<Vec<String>, OAuthProviderError> {
        let key = match sid {
            Some(sid) => self.sid_clients_key(subject, sid),
            None => self.subject_clients_key(subject),
        };
        let members: Vec<String> = self.pool.smembers(&key).await.map_err(unavailable)?;
        Ok(members
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect())
    }
}
