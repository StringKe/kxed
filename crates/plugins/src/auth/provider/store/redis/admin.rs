use super::unavailable;
use crate::auth::provider::{OAuthProviderError, StoredClient, StoredConsent, StoredToken};
use crate::redis::fred::prelude::{KeysInterface, SetsInterface};
use std::collections::BTreeSet;

impl super::RedisOAuthProviderStore {
    pub(super) async fn list_clients_inner(&self) -> Result<Vec<StoredClient>, OAuthProviderError> {
        let idx = self.key("clients", "all");
        let ids: Vec<String> = self.pool.smembers(&idx).await.map_err(unavailable)?;
        let mut out = Vec::new();
        for cid in ids {
            let key = self.key("client", &cid);
            if let Some((_, client)) = self.get_json::<StoredClient>(&key).await? {
                out.push(client);
            }
        }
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
        let key = self.key("client", client_id);
        let idx = self.key("clients", "all");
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
        let key = self.key("client", client_id);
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
        let key = self.key(
            "consent",
            &format!("{}:{}", consent.subject, consent.client_id),
        );
        self.set_json(&key, &consent, None).await?;
        let idx = self.key("client_consents", &consent.client_id);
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
        let idx = self.key("client_consents", client_id);
        let subs: Vec<String> = self.pool.smembers(&idx).await.map_err(unavailable)?;
        let mut out = Vec::new();
        for sub in subs {
            let key = self.key("consent", &format!("{sub}:{client_id}"));
            if let Some((_, consent)) = self.get_json::<StoredConsent>(&key).await? {
                if consent.revoked_at.is_none() {
                    out.push(consent);
                }
            }
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
        Ok(out)
    }

    pub(super) async fn revoke_consent_inner(
        &self,
        subject: &str,
        client_id: &str,
        now: i64,
    ) -> Result<bool, OAuthProviderError> {
        let key = self.key("consent", &format!("{subject}:{client_id}"));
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
        let idx = self.key("client_consents", client_id);
        let subs: Vec<String> = self.pool.smembers(&idx).await.map_err(unavailable)?;
        let mut count = 0_u64;
        for sub in subs {
            if self.revoke_consent_inner(&sub, client_id, now).await? {
                count += 1;
            }
        }
        Ok(count)
    }

    pub(super) async fn revoke_client_tokens_inner(
        &self,
        client_id: &str,
        now: i64,
    ) -> Result<u64, OAuthProviderError> {
        self.revoke_index(&self.key("client_tokens", client_id), now)
            .await
    }

    pub(super) async fn revoke_client_subject_tokens_inner(
        &self,
        client_id: &str,
        subject: &str,
        now: i64,
    ) -> Result<u64, OAuthProviderError> {
        let idx = self.key("client_tokens", client_id);
        let hashes: Vec<String> = self.pool.smembers(&idx).await.map_err(unavailable)?;
        let mut count = 0_u64;
        for hash in hashes {
            let key = self.key("tok", &hash);
            if let Some((_, tok)) = self.get_json::<StoredToken>(&key).await? {
                if tok.subject.as_deref() == Some(subject)
                    && tok.revoked_at.is_none()
                    && self.revoke_token_inner(&hash, now).await?
                {
                    count += 1;
                }
            }
        }
        Ok(count)
    }

    pub(super) async fn list_client_tokens_inner(
        &self,
        client_id: &str,
        now: i64,
    ) -> Result<Vec<StoredToken>, OAuthProviderError> {
        let idx = self.key("client_tokens", client_id);
        let hashes: Vec<String> = self.pool.smembers(&idx).await.map_err(unavailable)?;
        let mut out = Vec::new();
        for hash in hashes {
            let key = self.key("tok", &hash);
            if let Some((_, tok)) = self.get_json::<StoredToken>(&key).await? {
                if tok.is_active(now) {
                    out.push(tok);
                }
            }
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.issued_at));
        Ok(out)
    }

    pub(super) async fn list_client_active_subjects_inner(
        &self,
        client_id: &str,
        now: i64,
    ) -> Result<Vec<String>, OAuthProviderError> {
        let mut subjects = BTreeSet::new();
        for tok in self.list_client_tokens_inner(client_id, now).await? {
            if let Some(sub) = tok.subject {
                subjects.insert(sub);
            }
        }
        for consent in self.list_client_consents_inner(client_id).await? {
            subjects.insert(consent.subject);
        }
        Ok(subjects.into_iter().collect())
    }
}
