mod ops;
mod scripts;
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
use crate::redis::fred::prelude::{ClientLike, Expiration, KeysInterface};
use crate::redis::fred::types::{ClusterHash, CustomCommand};
use crate::redis::RedisPool;

const DEFAULT_PREFIX: &str = "kxed:oauth_provider";
pub(super) const REPLAY_RETENTION_SECS: i64 = 3600;
pub(super) const CAS_ATTEMPTS: usize = 6;
pub(super) const SLOW_DOWN_INCREMENT_SECS: u64 = 5;

/// 基于 [`RedisPool`] 的集群共享存储（兼容 Redis 与 Valkey）；键名附带 `{oauth_provider}` Cluster hash tag，禁止 `KEYS *`。
#[derive(Clone)]
pub struct RedisOAuthProviderStore {
    pub(super) pool: RedisPool,
    key_prefix: String,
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

    pub(super) fn key(&self, kind: &str, id: &str) -> String {
        format!(
            "{}:{{oauth_provider}}:{kind}:{}",
            self.key_prefix,
            escape_segment(id)
        )
    }

    pub(super) async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<(String, T)>, OAuthProviderError> {
        let raw: Option<String> = self.pool.get(key).await.map_err(unavailable)?;
        let Some(raw) = raw else {
            return Ok(None);
        };
        let value = serde_json::from_str(&raw)
            .map_err(|err| OAuthProviderError::storage_unavailable(err.to_string()))?;
        Ok(Some((raw, value)))
    }

    pub(super) async fn set_json<T: serde::Serialize>(
        &self,
        key: &str,
        value: &T,
        ttl_secs: Option<i64>,
    ) -> Result<(), OAuthProviderError> {
        let raw = serde_json::to_string(value)
            .map_err(|err| OAuthProviderError::internal(err.to_string()))?;
        let exp = ttl_secs.map(|s| Expiration::EX(s.max(1)));
        let _: () = self
            .pool
            .set(key, raw, exp, None, false)
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    pub(super) async fn cas_replace(
        &self,
        key: &str,
        expected: &str,
        replacement: &str,
        ttl_secs: i64,
    ) -> Result<bool, OAuthProviderError> {
        let command = CustomCommand::new_static("EVAL", ClusterHash::Offset(2), false);
        let args = vec![
            scripts::CAS_REPLACE_SCRIPT.to_owned(),
            "1".to_owned(),
            key.to_owned(),
            expected.to_owned(),
            replacement.to_owned(),
            ttl_secs.max(1).to_string(),
        ];
        let updated: i64 = self.pool.custom(command, args).await.map_err(unavailable)?;
        Ok(updated == 1)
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
                .get_json::<StoredClient>(&self.key("client", client_id))
                .await?
                .map(|(_, v)| v))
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
                .get_json::<StoredToken>(&self.key("tok", token_hash))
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
        Box::pin(async move { self.revoke_index(&self.key("grant", grant_id), now).await })
    }

    fn revoke_family<'a>(&'a self, family_id: &'a str, now: i64) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { self.revoke_index(&self.key("family", family_id), now).await })
    }

    fn active_clients_for_subject<'a>(
        &'a self,
        subject: &'a str,
        sid: Option<&'a str>,
    ) -> ProviderStoreFuture<'a, Vec<String>> {
        Box::pin(async move { self.active_clients_inner(subject, sid).await })
    }

    fn save_consent<'a>(&'a self, consent: StoredConsent) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move {
            let key = self.key(
                "consent",
                &format!("{}:{}", consent.subject, consent.client_id),
            );
            self.set_json(&key, &consent, None).await
        })
    }

    fn find_consent<'a>(
        &'a self,
        subject: &'a str,
        client_id: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredConsent>> {
        Box::pin(async move {
            let key = self.key("consent", &format!("{subject}:{client_id}"));
            Ok(self
                .get_json::<StoredConsent>(&key)
                .await?
                .map(|(_, v)| v)
                .filter(|c| c.revoked_at.is_none()))
        })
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

fn escape_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '{' => out.push_str("%7B"),
            '}' => out.push_str("%7D"),
            other => out.push(other),
        }
    }
    out
}

pub(super) fn unavailable(error: crate::redis::fred::error::Error) -> OAuthProviderError {
    OAuthProviderError::storage_unavailable(error.to_string())
}
