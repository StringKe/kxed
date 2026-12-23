use super::{State, SLOW_DOWN_INCREMENT_SECS};
use crate::auth::provider::store::FINISHED_LOGOUT_RETENTION_SECS;
use crate::auth::provider::{
    DeviceCodeStatus, DevicePollResult, LogoutDeliveryJob, LogoutDeliveryStatus, StoredDeviceCode,
};
use std::collections::BTreeSet;

impl super::MemoryOAuthProviderStore {
    pub(super) fn save_device_sync(&self, device: StoredDeviceCode) {
        let mut state = self.state.lock();
        state.user_code_index.insert(
            device.user_code_hash.clone(),
            device.device_code_hash.clone(),
        );
        state
            .device_codes
            .insert(device.device_code_hash.clone(), device);
    }

    pub(super) fn find_device_sync(&self, user_code_hash: &str) -> Option<StoredDeviceCode> {
        let state = self.state.lock();
        let dev_hash = state.user_code_index.get(user_code_hash)?;
        state.device_codes.get(dev_hash).cloned()
    }

    #[allow(clippy::type_complexity)]
    pub(super) fn approve_device_tuple(
        &self,
        (user_code_hash, subject, sid, auth_time, acr, amr, tenant, now): (
            &str,
            &str,
            Option<&str>,
            i64,
            Option<&str>,
            Vec<String>,
            Option<&str>,
            i64,
        ),
    ) -> bool {
        self.approve_device_sync(
            user_code_hash,
            subject,
            sid,
            auth_time,
            acr,
            amr,
            tenant,
            now,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn approve_device_sync(
        &self,
        user_code_hash: &str,
        subject: &str,
        sid: Option<&str>,
        auth_time: i64,
        acr: Option<&str>,
        amr: Vec<String>,
        tenant: Option<&str>,
        now: i64,
    ) -> bool {
        let mut state = self.state.lock();
        let Some(dev_hash) = state.user_code_index.get(user_code_hash).cloned() else {
            return false;
        };
        let Some(device) = state.device_codes.get_mut(&dev_hash) else {
            return false;
        };
        if device.status != DeviceCodeStatus::Pending || device.expires_at <= now {
            return false;
        }
        device.status = DeviceCodeStatus::Approved;
        device.subject = Some(subject.to_owned());
        device.sid = sid.map(str::to_owned);
        device.auth_time = Some(auth_time);
        device.acr = acr.map(str::to_owned);
        device.amr = amr;
        device.tenant = tenant.map(str::to_owned);
        true
    }

    pub(super) fn deny_device_sync(&self, user_code_hash: &str, now: i64) -> bool {
        let mut state = self.state.lock();
        let Some(dev_hash) = state.user_code_index.get(user_code_hash).cloned() else {
            return false;
        };
        let Some(device) = state.device_codes.get_mut(&dev_hash) else {
            return false;
        };
        if device.status != DeviceCodeStatus::Pending || device.expires_at <= now {
            return false;
        }
        device.status = DeviceCodeStatus::Denied;
        true
    }

    pub(super) fn poll_device_sync(
        &self,
        device_code_hash: &str,
        client_id: &str,
        now: i64,
    ) -> DevicePollResult {
        let mut state = self.state.lock();
        let Some(device) = state.device_codes.get_mut(device_code_hash) else {
            return DevicePollResult::NotFound;
        };
        if device.client_id != client_id {
            return DevicePollResult::NotFound;
        }
        if device.expires_at <= now || device.status == DeviceCodeStatus::Consumed {
            return DevicePollResult::Expired;
        }
        if device.status == DeviceCodeStatus::Denied {
            return DevicePollResult::Denied;
        }
        if let Some(last) = device.last_polled_at {
            if now.saturating_sub(last) < device.interval_secs as i64
                && device.status == DeviceCodeStatus::Pending
            {
                device.interval_secs = device
                    .interval_secs
                    .saturating_add(SLOW_DOWN_INCREMENT_SECS);
                device.last_polled_at = Some(now);
                return DevicePollResult::SlowDown {
                    next_interval_secs: device.interval_secs,
                };
            }
        }
        device.last_polled_at = Some(now);
        match device.status {
            DeviceCodeStatus::Pending => DevicePollResult::Pending,
            DeviceCodeStatus::Approved => {
                device.status = DeviceCodeStatus::Consumed;
                device.consumed_at = Some(now);
                DevicePollResult::Approved(Box::new(device.clone()))
            }
            DeviceCodeStatus::Denied => DevicePollResult::Denied,
            DeviceCodeStatus::Consumed => DevicePollResult::Expired,
        }
    }

    pub(super) fn list_backchannel_logout_clients_sync(
        &self,
    ) -> Vec<crate::auth::provider::StoredClient> {
        self.state
            .lock()
            .clients
            .values()
            .filter(|c| {
                c.is_active
                    && c.backchannel_logout_uri
                        .as_deref()
                        .is_some_and(|u| !u.trim().is_empty())
            })
            .cloned()
            .collect()
    }

    pub(super) fn enqueue_logout_sync(&self, job: LogoutDeliveryJob) {
        let mut state = self.state.lock();
        state.logout_leases.remove(&job.jti);
        state.logout_jobs.insert(job.jti.clone(), job);
    }

    pub(super) fn due_logouts_sync(&self, now: i64, limit: usize) -> Vec<LogoutDeliveryJob> {
        let state = self.state.lock();
        let mut jobs: Vec<_> = state
            .logout_jobs
            .values()
            .filter(|job| {
                job.status == LogoutDeliveryStatus::Pending
                    && job.next_attempt_at <= now
                    && state
                        .logout_leases
                        .get(&job.jti)
                        .is_none_or(|(_, until)| *until <= now)
            })
            .cloned()
            .collect();
        jobs.sort_by_key(|job| job.next_attempt_at);
        jobs.truncate(limit);
        jobs
    }

    pub(super) fn claim_due_logouts_sync(
        &self,
        lease_owner: &str,
        now: i64,
        lease_until: i64,
        limit: usize,
    ) -> Vec<LogoutDeliveryJob> {
        let mut state = self.state.lock();
        let mut jobs: Vec<_> = state
            .logout_jobs
            .values()
            .filter(|job| {
                job.status == LogoutDeliveryStatus::Pending
                    && job.next_attempt_at <= now
                    && state
                        .logout_leases
                        .get(&job.jti)
                        .is_none_or(|(_, until)| *until <= now)
            })
            .cloned()
            .collect();
        jobs.sort_by_key(|job| job.next_attempt_at);
        jobs.truncate(limit);
        for job in &jobs {
            state
                .logout_leases
                .insert(job.jti.clone(), (lease_owner.to_owned(), lease_until));
        }
        jobs
    }

    pub(super) fn update_logout_sync(
        &self,
        jti: &str,
        lease_owner: &str,
        status: LogoutDeliveryStatus,
        attempts: u32,
        next_attempt_at: i64,
        last_error: Option<&str>,
    ) -> bool {
        let mut state = self.state.lock();
        let owned = state
            .logout_leases
            .get(jti)
            .is_some_and(|(owner, _)| owner == lease_owner);
        if !owned {
            return false;
        }
        state.logout_leases.remove(jti);
        if let Some(job) = state.logout_jobs.get_mut(jti) {
            job.status = status;
            job.attempts = attempts;
            job.next_attempt_at = next_attempt_at;
            job.last_error = last_error.map(str::to_owned);
            true
        } else {
            false
        }
    }

    pub(super) fn has_expired_sync(&self, before: i64) -> bool {
        let state = self.state.lock();
        let mut expiries = (state.auth_codes.values().map(|code| code.expires_at))
            .chain(state.tokens.values().map(|token| token.expires_at))
            .chain(state.device_codes.values().map(|device| device.expires_at));
        expiries.any(|expires_at| expires_at < before)
    }

    pub(super) fn purge_expired_sync(&self, before: i64) -> u64 {
        let mut state = self.state.lock();
        purge_locked(&mut state, before, usize::MAX)
    }

    pub(super) fn purge_expired_batch_sync(&self, before: i64, batch_limit: usize) -> u64 {
        let mut state = self.state.lock();
        purge_locked(&mut state, before, batch_limit.max(1))
    }
}

fn purge_locked(state: &mut State, before: i64, limit: usize) -> u64 {
    let mut removed = 0_u64;
    let code_keys: Vec<String> = state
        .auth_codes
        .iter()
        .filter(|(_, code)| code.expires_at < before)
        .take(limit)
        .map(|(k, _)| k.clone())
        .collect();
    for key in code_keys {
        if state.auth_codes.remove(&key).is_some() {
            removed += 1;
        }
    }
    let token_keys: Vec<String> = state
        .tokens
        .iter()
        .filter(|(_, token)| token.expires_at < before)
        .take(limit)
        .map(|(k, _)| k.clone())
        .collect();
    for key in token_keys {
        if state.tokens.remove(&key).is_some() {
            removed += 1;
        }
    }
    let dev_keys: Vec<String> = state
        .device_codes
        .iter()
        .filter(|(_, dev)| dev.expires_at < before)
        .take(limit)
        .map(|(k, _)| k.clone())
        .collect();
    for key in dev_keys {
        if state.device_codes.remove(&key).is_some() {
            removed += 1;
        }
    }
    let finished_before = before.saturating_sub(FINISHED_LOGOUT_RETENTION_SECS);
    let finished: Vec<String> = state
        .logout_jobs
        .iter()
        .filter(|(_, job)| {
            job.status != LogoutDeliveryStatus::Pending && job.next_attempt_at < finished_before
        })
        .take(limit)
        .map(|(jti, _)| jti.clone())
        .collect();
    for jti in finished {
        if state.logout_jobs.remove(&jti).is_some() {
            removed += 1;
        }
    }
    let live_dev: BTreeSet<String> = state.device_codes.keys().cloned().collect();
    state
        .user_code_index
        .retain(|_, dev_hash| live_dev.contains(dev_hash));
    removed
}
