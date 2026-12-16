use super::{State, SLOW_DOWN_INCREMENT_SECS};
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
        self.state.lock().logout_jobs.insert(job.jti.clone(), job);
    }

    pub(super) fn due_logouts_sync(&self, now: i64, limit: usize) -> Vec<LogoutDeliveryJob> {
        let state = self.state.lock();
        let mut jobs: Vec<_> = state
            .logout_jobs
            .values()
            .filter(|job| job.status == LogoutDeliveryStatus::Pending && job.next_attempt_at <= now)
            .cloned()
            .collect();
        jobs.sort_by_key(|job| job.next_attempt_at);
        jobs.truncate(limit);
        jobs
    }

    pub(super) fn update_logout_sync(
        &self,
        jti: &str,
        status: LogoutDeliveryStatus,
        attempts: u32,
        next_attempt_at: i64,
        last_error: Option<&str>,
    ) {
        if let Some(job) = self.state.lock().logout_jobs.get_mut(jti) {
            job.status = status;
            job.attempts = attempts;
            job.next_attempt_at = next_attempt_at;
            job.last_error = last_error.map(str::to_owned);
        }
    }

    pub(super) fn purge_expired_sync(&self, before: i64) -> u64 {
        let mut state = self.state.lock();
        purge_locked(&mut state, before)
    }
}

fn purge_locked(state: &mut State, before: i64) -> u64 {
    let mut removed = 0_u64;
    let codes_before = state.auth_codes.len();
    state.auth_codes.retain(|_, code| code.expires_at > before);
    removed += (codes_before - state.auth_codes.len()) as u64;
    let tokens_before = state.tokens.len();
    state.tokens.retain(|_, token| token.expires_at > before);
    removed += (tokens_before - state.tokens.len()) as u64;
    let dev_before = state.device_codes.len();
    state.device_codes.retain(|_, dev| dev.expires_at > before);
    let live_dev: BTreeSet<String> = state.device_codes.keys().cloned().collect();
    state
        .user_code_index
        .retain(|_, dev_hash| live_dev.contains(dev_hash));
    removed += (dev_before - state.device_codes.len()) as u64;
    removed
}
