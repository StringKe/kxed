mod admin;
mod keys;
mod ops;
mod scripts;
#[cfg(test)]
mod tests;
mod tokens;

use super::{
    AuthCodeConsumeResult, DevicePollResult, OAuthProviderStore, ProviderStoreFuture,
    RefreshConsumeResult,
};
use crate::auth::config::is_valid_redis_key_prefix;
use crate::auth::provider::{
    LogoutDeliveryJob, LogoutDeliveryStatus, OAuthProviderError, StoredAuthCode, StoredClient,
    StoredConsent, StoredDeviceCode, StoredToken,
};
use crate::redis::RedisPool;

const DEFAULT_PREFIX: &str = "kxed:oauth_provider";
pub(super) const REPLAY_RETENTION_SECS: i64 = 3600;
pub(super) const CAS_ATTEMPTS: usize = 6;
pub(super) const SLOW_DOWN_INCREMENT_SECS: u64 = 5;

/// 基于 [`RedisPool`] 的集群共享存储（兼容 Redis/Valkey 的单机、主备、Sentinel 与 Cluster 四类拓扑）；按实体细粒度 hash tag 分片并自动按槽位分组批量读取，禁止 `KEYS *`。
#[derive(Clone)]
pub struct RedisOAuthProviderStore {
    pub(super) pool: RedisPool,
    pub(super) key_prefix: String,
}

impl std::fmt::Debug for RedisOAuthProviderStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RedisOAuthProviderStore")
            .field("key_prefix", &self.key_prefix)
            .finish()
    }
}

impl RedisOAuthProviderStore {
    /// 使用指定 [`RedisPool`] 与默认键前缀构造存储。
    pub fn new(pool: RedisPool) -> Self {
        Self {
            pool,
            key_prefix: DEFAULT_PREFIX.to_owned(),
        }
    }

    /// 覆写应用级键名前缀以隔离共享 Redis / Valkey 中的多套应用。
    pub fn with_key_prefix(
        mut self,
        prefix: impl Into<String>,
    ) -> Result<Self, OAuthProviderError> {
        let prefix = prefix.into();
        if !is_valid_redis_key_prefix(&prefix) {
            return Err(OAuthProviderError::invalid_config(
                "invalid redis key prefix for OAuth provider",
            ));
        }
        self.key_prefix = prefix;
        Ok(self)
    }
}

impl OAuthProviderStore for RedisOAuthProviderStore {
    fn upsert_client<'a>(&'a self, client: StoredClient) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move { self.upsert_client_inner(client).await })
    }

    fn find_client<'a>(
        &'a self,
        client_id: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredClient>> {
        Box::pin(async move {
            Ok(self
                .get_json::<StoredClient>(&self.client_key(client_id))
                .await?
                .map(|(_, v)| v))
        })
    }

    fn list_clients(&self) -> ProviderStoreFuture<'_, Vec<StoredClient>> {
        Box::pin(async move { self.list_clients_inner().await })
    }

    fn delete_client<'a>(&'a self, client_id: &'a str) -> ProviderStoreFuture<'a, bool> {
        Box::pin(async move { self.delete_client_inner(client_id).await })
    }

    fn touch_client_used<'a>(
        &'a self,
        client_id: &'a str,
        secret_id: Option<&'a str>,
        now: i64,
    ) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move {
            self.touch_client_used_inner(client_id, secret_id, now)
                .await
        })
    }

    fn list_backchannel_logout_clients(&self) -> ProviderStoreFuture<'_, Vec<StoredClient>> {
        Box::pin(async move { self.list_backchannel_logout_clients_inner().await })
    }

    fn save_auth_code<'a>(&'a self, code: StoredAuthCode) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move { self.save_auth_code_inner(code).await })
    }

    fn consume_auth_code<'a>(
        &'a self,
        code_hash: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, AuthCodeConsumeResult> {
        Box::pin(async move { self.consume_auth_code_inner(code_hash, now).await })
    }

    fn save_token<'a>(&'a self, token: StoredToken) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move { self.save_token_inner(token).await })
    }

    fn find_token<'a>(
        &'a self,
        token_hash: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredToken>> {
        Box::pin(async move {
            Ok(self
                .get_json::<StoredToken>(&self.token_key(token_hash))
                .await?
                .map(|(_, v)| v))
        })
    }

    fn consume_refresh_token<'a>(
        &'a self,
        token_hash: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, RefreshConsumeResult> {
        Box::pin(async move { self.consume_refresh_inner(token_hash, now).await })
    }

    fn revoke_token<'a>(&'a self, token_hash: &'a str, now: i64) -> ProviderStoreFuture<'a, bool> {
        Box::pin(async move { self.revoke_token_inner(token_hash, now).await })
    }

    fn revoke_grant<'a>(&'a self, grant_id: &'a str, now: i64) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { self.revoke_index(&self.grant_key(grant_id), now).await })
    }

    fn revoke_family<'a>(&'a self, family_id: &'a str, now: i64) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { self.revoke_index(&self.family_key(family_id), now).await })
    }

    fn revoke_client_tokens<'a>(
        &'a self,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { self.revoke_client_tokens_inner(client_id, now).await })
    }

    fn revoke_client_subject_tokens<'a>(
        &'a self,
        client_id: &'a str,
        subject: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move {
            self.revoke_client_subject_tokens_inner(client_id, subject, now)
                .await
        })
    }

    fn list_client_tokens<'a>(
        &'a self,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, Vec<StoredToken>> {
        Box::pin(async move { self.list_client_tokens_inner(client_id, now).await })
    }

    fn list_client_active_subjects<'a>(
        &'a self,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, Vec<String>> {
        Box::pin(async move { self.list_client_active_subjects_inner(client_id, now).await })
    }

    fn active_clients_for_subject<'a>(
        &'a self,
        subject: &'a str,
        sid: Option<&'a str>,
    ) -> ProviderStoreFuture<'a, Vec<String>> {
        Box::pin(async move { self.active_clients_inner(subject, sid).await })
    }

    fn save_consent<'a>(&'a self, consent: StoredConsent) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move { self.save_consent_inner(consent).await })
    }

    fn find_consent<'a>(
        &'a self,
        subject: &'a str,
        client_id: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredConsent>> {
        Box::pin(async move {
            let key = self.consent_key(subject, client_id);
            Ok(self
                .get_json::<StoredConsent>(&key)
                .await?
                .map(|(_, v)| v)
                .filter(|c| c.revoked_at.is_none()))
        })
    }

    fn list_client_consents<'a>(
        &'a self,
        client_id: &'a str,
    ) -> ProviderStoreFuture<'a, Vec<StoredConsent>> {
        Box::pin(async move { self.list_client_consents_inner(client_id).await })
    }

    fn revoke_consent<'a>(
        &'a self,
        subject: &'a str,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, bool> {
        Box::pin(async move { self.revoke_consent_inner(subject, client_id, now).await })
    }

    fn revoke_client_consents<'a>(
        &'a self,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { self.revoke_client_consents_inner(client_id, now).await })
    }

    fn save_device_code<'a>(&'a self, device: StoredDeviceCode) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move { self.save_device_code_inner(device).await })
    }

    fn find_device_by_user_code<'a>(
        &'a self,
        user_code_hash: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredDeviceCode>> {
        Box::pin(async move { self.find_device_by_user_code_inner(user_code_hash).await })
    }

    fn approve_device_code<'a>(
        &'a self,
        user_code_hash: &'a str,
        subject: &'a str,
        sid: Option<&'a str>,
        auth_time: i64,
        acr: Option<&'a str>,
        amr: Vec<String>,
        tenant: Option<&'a str>,
        now: i64,
    ) -> ProviderStoreFuture<'a, bool> {
        Box::pin(async move {
            self.approve_device_code_inner(
                user_code_hash,
                subject,
                sid,
                auth_time,
                acr,
                amr,
                tenant,
                now,
            )
            .await
        })
    }

    fn deny_device_code<'a>(
        &'a self,
        user_code_hash: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, bool> {
        Box::pin(async move { self.deny_device_code_inner(user_code_hash, now).await })
    }

    fn poll_device_code<'a>(
        &'a self,
        device_code_hash: &'a str,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, DevicePollResult> {
        Box::pin(async move {
            self.poll_device_code_inner(device_code_hash, client_id, now)
                .await
        })
    }

    fn enqueue_logout_delivery<'a>(
        &'a self,
        job: LogoutDeliveryJob,
    ) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move { self.enqueue_logout_inner(job).await })
    }

    fn due_logout_deliveries<'a>(
        &'a self,
        now: i64,
        limit: usize,
    ) -> ProviderStoreFuture<'a, Vec<LogoutDeliveryJob>> {
        Box::pin(async move { self.due_logouts_inner(now, limit).await })
    }

    fn claim_due_logout_deliveries<'a>(
        &'a self,
        lease_owner: &'a str,
        now: i64,
        lease_until: i64,
        limit: usize,
    ) -> ProviderStoreFuture<'a, Vec<LogoutDeliveryJob>> {
        Box::pin(async move {
            self.claim_due_logouts_inner(lease_owner, now, lease_until, limit)
                .await
        })
    }

    fn update_logout_delivery<'a>(
        &'a self,
        jti: &'a str,
        status: LogoutDeliveryStatus,
        attempts: u32,
        next_attempt_at: i64,
        last_error: Option<&'a str>,
    ) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move {
            self.update_logout_inner(jti, status, attempts, next_attempt_at, last_error)
                .await
        })
    }

    fn purge_expired<'a>(&'a self, _before: i64) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { Ok(0) })
    }
}

pub(super) fn unavailable(error: crate::redis::fred::error::Error) -> OAuthProviderError {
    OAuthProviderError::storage_unavailable(error.to_string())
}
