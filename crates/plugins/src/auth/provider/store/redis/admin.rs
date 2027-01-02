use super::unavailable;
use crate::auth::provider::{OAuthProviderError, StoredClient, StoredConsent, StoredToken};
use crate::redis::fred::prelude::{KeysInterface, SetsInterface};
use std::collections::BTreeSet;

impl super::RedisOAuthProviderStore {
    pub(super) async fn list_clients_inner(&self) -> Result<Vec<StoredClient>, OAuthProviderError> {
        let idx = self.clients_index_key();
        let ids: Vec<String> = self.pool.smembers(&idx).await.map_err(unavailable)?;
        let keys: Vec<String> = ids.iter().map(|cid| self.client_key(cid)).collect();
        let mut out: Vec<StoredClient> = self
            .mget_json::<StoredClient>(&keys)
            .await?
            .into_iter()
            .flatten()
            .map(|(_, client)| client)
            .collect();
        out.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| a.client_id.cmp(&b.client_id))
        });
        Ok(out)
    }

    pub(super) async fn delete_client_inner(
        &self,
        client_id: &str,
    ) -> Result<bool, OAuthProviderError> {
        let key = self.client_key(client_id);
        let idx = self.clients_index_key();
        let removed: i64 = self.pool.del(&key).await.map_err(unavailable)?;
        let _: i64 = self.pool.srem(&idx, client_id).await.map_err(unavailable)?;
        Ok(removed > 0)
    }

    pub(super) async fn touch_client_used_inner(
        &self,
        client_id: &str,
        secret_id: Option<&str>,
        now: i64,
    ) -> Result<(), OAuthProviderError> {
        let key = self.client_key(client_id);
        let Some((_, mut client)) = self.get_json::<StoredClient>(&key).await? else {
            return Ok(());
        };
        client.last_used_at = Some(now);
        if let Some(target) = secret_id {
            for secret in &mut client.secrets {
                if secret.id == target {
                    secret.last_used_at = Some(now);
                }
            }
        }
        self.set_json(&key, &client, None).await
    }

    pub(super) async fn save_consent_inner(
        &self,
        consent: StoredConsent,
    ) -> Result<(), OAuthProviderError> {
        let key = self.consent_key(&consent.subject, &consent.client_id);
        self.set_json(&key, &consent, None).await?;
        let idx = self.client_consents_key(&consent.client_id);
        let _: i64 = self
            .pool
            .sadd(&idx, &consent.subject)
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    pub(super) async fn list_client_consents_inner(
        &self,
        client_id: &str,
    ) -> Result<Vec<StoredConsent>, OAuthProviderError> {
        let idx = self.client_consents_key(client_id);
        let subs: Vec<String> = self.pool.smembers(&idx).await.map_err(unavailable)?;
        let keys: Vec<String> = subs
            .iter()
            .map(|sub| self.consent_key(sub, client_id))
            .collect();
        let mut out: Vec<StoredConsent> = self
            .mget_json::<StoredConsent>(&keys)
            .await?
            .into_iter()
            .flatten()
            .map(|(_, consent)| consent)
            .filter(|consent| consent.revoked_at.is_none())
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
        Ok(out)
    }

    pub(super) async fn revoke_consent_inner(
        &self,
        subject: &str,
        client_id: &str,
        now: i64,
    ) -> Result<bool, OAuthProviderError> {
        let key = self.consent_key(subject, client_id);
        let Some((_, mut consent)) = self.get_json::<StoredConsent>(&key).await? else {
            return Ok(false);
        };
        if consent.revoked_at.is_some() {
            return Ok(false);
        }
        consent.revoked_at = Some(now);
        consent.updated_at = now;
        self.set_json(&key, &consent, None).await?;
        Ok(true)
    }

    pub(super) async fn revoke_client_consents_inner(
        &self,
        client_id: &str,
        now: i64,
    ) -> Result<u64, OAuthProviderError> {
        let idx = self.client_consents_key(client_id);
        let subs: Vec<String> = self.pool.smembers(&idx).await.map_err(unavailable)?;
        let keys: Vec<String> = subs
            .iter()
            .map(|sub| self.consent_key(sub, client_id))
            .collect();
        let loaded = self.mget_json::<StoredConsent>(&keys).await?;
        let mut join_set = tokio::task::JoinSet::new();
        for (key, item) in keys.into_iter().zip(loaded) {
            let Some((_, mut consent)) = item else {
                continue;
            };
            if consent.revoked_at.is_some() {
                continue;
            }
            consent.revoked_at = Some(now);
            consent.updated_at = now;
            let store = self.clone();
            join_set.spawn(async move {
                store.set_json(&key, &consent, None).await?;
                Ok::<_, OAuthProviderError>(1_u64)
            });
        }
        let mut count = 0_u64;
        while let Some(res) = join_set.join_next().await {
            count +=
                res.map_err(|err| OAuthProviderError::storage_unavailable(err.to_string()))??;
        }
        Ok(count)
    }

    pub(super) async fn revoke_client_tokens_inner(
        &self,
        client_id: &str,
        now: i64,
    ) -> Result<u64, OAuthProviderError> {
        self.revoke_index(&self.client_tokens_key(client_id), now)
            .await
    }

    pub(super) async fn revoke_client_subject_tokens_inner(
        &self,
        client_id: &str,
        subject: &str,
        now: i64,
    ) -> Result<u64, OAuthProviderError> {
        let idx = self.client_tokens_key(client_id);
        let hashes: Vec<String> = self.pool.smembers(&idx).await.map_err(unavailable)?;
        let keys: Vec<String> = hashes.iter().map(|h| self.token_key(h)).collect();
        let loaded = self.mget_json::<StoredToken>(&keys).await?;
        let mut join_set = tokio::task::JoinSet::new();
        for (hash, item) in hashes.into_iter().zip(loaded) {
            let Some((_, tok)) = item else {
                continue;
            };
            if tok.subject.as_deref() == Some(subject) && tok.revoked_at.is_none() {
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

    pub(super) async fn list_client_tokens_inner(
        &self,
        client_id: &str,
        now: i64,
    ) -> Result<Vec<StoredToken>, OAuthProviderError> {
        let idx = self.client_tokens_key(client_id);
        let hashes: Vec<String> = self.pool.smembers(&idx).await.map_err(unavailable)?;
        let keys: Vec<String> = hashes.iter().map(|h| self.token_key(h)).collect();
        let mut out: Vec<StoredToken> = self
            .mget_json::<StoredToken>(&keys)
            .await?
            .into_iter()
            .flatten()
            .map(|(_, tok)| tok)
            .filter(|tok| tok.is_active(now))
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.issued_at));
        Ok(out)
    }

    pub(super) async fn list_client_active_subjects_inner(
        &self,
        client_id: &str,
        now: i64,
    ) -> Result<Vec<String>, OAuthProviderError> {
        let (tokens, consents) = tokio::try_join!(
            Box::pin(self.list_client_tokens_inner(client_id, now)),
            Box::pin(self.list_client_consents_inner(client_id)),
        )?;
        let mut subjects = BTreeSet::new();
        for tok in tokens {
            if let Some(sub) = tok.subject {
                subjects.insert(sub);
            }
        }
        for consent in consents {
            subjects.insert(consent.subject);
        }
        Ok(subjects.into_iter().collect())
    }
}
