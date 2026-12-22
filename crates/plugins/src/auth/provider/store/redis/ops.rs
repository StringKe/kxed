use super::{unavailable, CAS_ATTEMPTS, SLOW_DOWN_INCREMENT_SECS};
use crate::auth::provider::{
    DeviceCodeStatus, DevicePollResult, LogoutDeliveryJob, LogoutDeliveryStatus,
    OAuthProviderError, StoredDeviceCode,
};
use crate::redis::fred::prelude::{Expiration, KeysInterface, SetOptions, SetsInterface};

impl super::RedisOAuthProviderStore {
    pub(super) async fn save_device_code_inner(
        &self,
        device: StoredDeviceCode,
    ) -> Result<(), OAuthProviderError> {
        let dev_key = self.device_code_key(&device.device_code_hash);
        let usr_key = self.device_user_code_key(&device.user_code_hash);
        let ttl = device.expires_at.max(60);
        self.set_json(&dev_key, &device, Some(ttl)).await?;
        let _: () = self
            .pool
            .set(
                &usr_key,
                &device.device_code_hash,
                Some(Expiration::EX(ttl)),
                None,
                false,
            )
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    pub(super) async fn find_device_by_user_code_inner(
        &self,
        user_code_hash: &str,
    ) -> Result<Option<StoredDeviceCode>, OAuthProviderError> {
        let usr_key = self.device_user_code_key(user_code_hash);
        let Some(dev_hash) = self
            .pool
            .get::<Option<String>, _>(&usr_key)
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let dev_key = self.device_code_key(&dev_hash);
        Ok(self
            .get_json::<StoredDeviceCode>(&dev_key)
            .await?
            .map(|(_, v)| v))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn approve_device_code_inner(
        &self,
        user_code_hash: &str,
        subject: &str,
        sid: Option<&str>,
        auth_time: i64,
        acr: Option<&str>,
        amr: Vec<String>,
        tenant: Option<&str>,
        now: i64,
    ) -> Result<bool, OAuthProviderError> {
        let usr_key = self.device_user_code_key(user_code_hash);
        let Some(dev_hash) = self
            .pool
            .get::<Option<String>, _>(&usr_key)
            .await
            .map_err(unavailable)?
        else {
            return Ok(false);
        };
        let dev_key = self.device_code_key(&dev_hash);
        for _ in 0..CAS_ATTEMPTS {
            let Some((raw, mut dev)) = self.get_json::<StoredDeviceCode>(&dev_key).await? else {
                return Ok(false);
            };
            if dev.status != DeviceCodeStatus::Pending || dev.expires_at <= now {
                return Ok(false);
            }
            dev.status = DeviceCodeStatus::Approved;
            dev.subject = Some(subject.to_owned());
            dev.sid = sid.map(str::to_owned);
            dev.auth_time = Some(auth_time);
            dev.acr = acr.map(str::to_owned);
            dev.amr = amr.clone();
            dev.tenant = tenant.map(str::to_owned);
            let next = serde_json::to_string(&dev)
                .map_err(|err| OAuthProviderError::internal(err.to_string()))?;
            let ttl = dev.expires_at.saturating_sub(now).max(60);
            if self.cas_replace(&dev_key, &raw, &next, ttl).await? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) async fn deny_device_code_inner(
        &self,
        user_code_hash: &str,
        now: i64,
    ) -> Result<bool, OAuthProviderError> {
        let usr_key = self.device_user_code_key(user_code_hash);
        let Some(dev_hash) = self
            .pool
            .get::<Option<String>, _>(&usr_key)
            .await
            .map_err(unavailable)?
        else {
            return Ok(false);
        };
        let dev_key = self.device_code_key(&dev_hash);
        for _ in 0..CAS_ATTEMPTS {
            let Some((raw, mut dev)) = self.get_json::<StoredDeviceCode>(&dev_key).await? else {
                return Ok(false);
            };
            if dev.status != DeviceCodeStatus::Pending || dev.expires_at <= now {
                return Ok(false);
            }
            dev.status = DeviceCodeStatus::Denied;
            let next = serde_json::to_string(&dev)
                .map_err(|err| OAuthProviderError::internal(err.to_string()))?;
            let ttl = dev.expires_at.saturating_sub(now).max(60);
            if self.cas_replace(&dev_key, &raw, &next, ttl).await? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) async fn poll_device_code_inner(
        &self,
        device_code_hash: &str,
        client_id: &str,
        now: i64,
    ) -> Result<DevicePollResult, OAuthProviderError> {
        let dev_key = self.device_code_key(device_code_hash);
        for _ in 0..CAS_ATTEMPTS {
            let Some((raw, mut dev)) = self.get_json::<StoredDeviceCode>(&dev_key).await? else {
                return Ok(DevicePollResult::NotFound);
            };
            if dev.client_id != client_id {
                return Ok(DevicePollResult::NotFound);
            }
            if dev.expires_at <= now || dev.status == DeviceCodeStatus::Consumed {
                return Ok(DevicePollResult::Expired);
            }
            if dev.status == DeviceCodeStatus::Denied {
                return Ok(DevicePollResult::Denied);
            }
            let ttl = dev.expires_at.saturating_sub(now).max(60);
            if dev.status == DeviceCodeStatus::Pending {
                let too_fast = dev
                    .last_polled_at
                    .is_some_and(|last| now.saturating_sub(last) < dev.interval_secs as i64);
                dev.last_polled_at = Some(now);
                if too_fast {
                    dev.interval_secs = dev.interval_secs.saturating_add(SLOW_DOWN_INCREMENT_SECS);
                }
                let next = serde_json::to_string(&dev)
                    .map_err(|err| OAuthProviderError::internal(err.to_string()))?;
                if self.cas_replace(&dev_key, &raw, &next, ttl).await? {
                    return Ok(if too_fast {
                        DevicePollResult::SlowDown {
                            next_interval_secs: dev.interval_secs,
                        }
                    } else {
                        DevicePollResult::Pending
                    });
                }
                continue;
            }
            dev.status = DeviceCodeStatus::Consumed;
            dev.consumed_at = Some(now);
            dev.last_polled_at = Some(now);
            let next = serde_json::to_string(&dev)
                .map_err(|err| OAuthProviderError::internal(err.to_string()))?;
            if self.cas_replace(&dev_key, &raw, &next, ttl).await? {
                return Ok(DevicePollResult::Approved(Box::new(dev)));
            }
        }
        Err(OAuthProviderError::storage_unavailable(
            "redis CAS conflict polling device code",
        ))
    }

    pub(super) async fn upsert_client_inner(
        &self,
        client: crate::auth::provider::StoredClient,
    ) -> Result<(), OAuthProviderError> {
        let key = self.client_key(&client.client_id);
        let idx = self.clients_index_key();
        self.set_json(&key, &client, None).await?;
        let _: i64 = self
            .pool
            .sadd(&idx, &client.client_id)
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    pub(super) async fn list_backchannel_logout_clients_inner(
        &self,
    ) -> Result<Vec<crate::auth::provider::StoredClient>, OAuthProviderError> {
        let idx = self.clients_index_key();
        let ids: Vec<String> = self.pool.smembers(&idx).await.map_err(unavailable)?;
        let keys: Vec<String> = ids.iter().map(|cid| self.client_key(cid)).collect();
        let out = self
            .mget_json::<crate::auth::provider::StoredClient>(&keys)
            .await?
            .into_iter()
            .flatten()
            .map(|(_, client)| client)
            .filter(|client| {
                client.is_active
                    && client
                        .backchannel_logout_uri
                        .as_deref()
                        .is_some_and(|u| !u.trim().is_empty())
            })
            .collect();
        Ok(out)
    }

    pub(super) async fn enqueue_logout_inner(
        &self,
        job: LogoutDeliveryJob,
    ) -> Result<(), OAuthProviderError> {
        let key = self.logout_key(&job.jti);
        let idx = self.logout_pending_index_key();
        self.set_json(&key, &job, Some(86_400)).await?;
        let _: i64 = self.pool.sadd(&idx, &job.jti).await.map_err(unavailable)?;
        Ok(())
    }

    pub(super) async fn due_logouts_inner(
        &self,
        now: i64,
        limit: usize,
    ) -> Result<Vec<LogoutDeliveryJob>, OAuthProviderError> {
        let idx = self.logout_pending_index_key();
        let jtis: Vec<String> = self.pool.smembers(&idx).await.map_err(unavailable)?;
        let keys: Vec<String> = jtis.iter().map(|jti| self.logout_key(jti)).collect();
        let mut out: Vec<LogoutDeliveryJob> = self
            .mget_json::<LogoutDeliveryJob>(&keys)
            .await?
            .into_iter()
            .flatten()
            .map(|(_, job)| job)
            .filter(|job| job.status == LogoutDeliveryStatus::Pending && job.next_attempt_at <= now)
            .collect();
        out.sort_by_key(|job| job.next_attempt_at);
        out.truncate(limit);
        Ok(out)
    }

    pub(super) async fn claim_due_logouts_inner(
        &self,
        lease_owner: &str,
        now: i64,
        lease_until: i64,
        limit: usize,
    ) -> Result<Vec<LogoutDeliveryJob>, OAuthProviderError> {
        let candidates = self.due_logouts_inner(now, limit).await?;
        let ttl = lease_until.saturating_sub(now).max(1);
        let mut claimed = Vec::with_capacity(candidates.len());
        for job in candidates {
            let lease_key = self.logout_lease_key(&job.jti);
            let acquired: Option<String> = self
                .pool
                .set(
                    &lease_key,
                    lease_owner,
                    Some(Expiration::EX(ttl)),
                    Some(SetOptions::NX),
                    false,
                )
                .await
                .map_err(unavailable)?;
            if acquired.is_some() {
                claimed.push(job);
            }
        }
        Ok(claimed)
    }

    pub(super) async fn update_logout_inner(
        &self,
        jti: &str,
        lease_owner: &str,
        status: LogoutDeliveryStatus,
        attempts: u32,
        next_attempt_at: i64,
        last_error: Option<&str>,
    ) -> Result<bool, OAuthProviderError> {
        let lease_key = self.logout_lease_key(jti);
        let key = self.logout_key(jti);
        let Some((_, mut job)) = self.get_json::<LogoutDeliveryJob>(&key).await? else {
            return Ok(false);
        };
        job.status = status;
        job.attempts = attempts;
        job.next_attempt_at = next_attempt_at;
        job.last_error = last_error.map(str::to_owned);
        let raw = serde_json::to_string(&job)
            .map_err(|err| OAuthProviderError::internal(err.to_string()))?;
        let updated = self
            .update_logout_if_owned(&lease_key, &key, lease_owner, &raw, 86_400)
            .await?;
        if updated && status != LogoutDeliveryStatus::Pending {
            let idx = self.logout_pending_index_key();
            let _: i64 = self.pool.srem(&idx, jti).await.map_err(unavailable)?;
        }
        Ok(updated)
    }
}
