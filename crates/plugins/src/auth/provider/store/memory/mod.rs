mod device_logout;

use super::{
    AuthCodeConsumeResult, DevicePollResult, OAuthProviderStore, ProviderStoreFuture,
    RefreshConsumeResult,
};
use crate::auth::provider::{
    LogoutDeliveryJob, LogoutDeliveryStatus, StoredAuthCode, StoredClient, StoredConsent,
    StoredDeviceCode, StoredToken, StoredTokenKind,
};
use parking_lot::Mutex;
use std::collections::{BTreeSet, HashMap};

pub(super) const SLOW_DOWN_INCREMENT_SECS: u64 = 5;

#[derive(Default)]
pub(super) struct State {
    pub(super) clients: HashMap<String, StoredClient>,
    pub(super) auth_codes: HashMap<String, StoredAuthCode>,
    pub(super) tokens: HashMap<String, StoredToken>,
    pub(super) consents: HashMap<(String, String), StoredConsent>,
    pub(super) device_codes: HashMap<String, StoredDeviceCode>,
    pub(super) user_code_index: HashMap<String, String>,
    pub(super) logout_jobs: HashMap<String, LogoutDeliveryJob>,
}

/// 进程内内存存储实现：单互斥锁保障全部授权码、刷新链与设备码状态转换的原子并发安全。
#[derive(Default)]
pub struct MemoryOAuthProviderStore {
    pub(super) state: Mutex<State>,
}

impl std::fmt::Debug for MemoryOAuthProviderStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemoryOAuthProviderStore").finish()
    }
}

impl MemoryOAuthProviderStore {
    /// 创建空的内存存储实例。
    pub fn new() -> Self {
        Self::default()
    }
}

impl OAuthProviderStore for MemoryOAuthProviderStore {
    fn is_process_local(&self) -> bool {
        true
    }

    fn upsert_client<'a>(&'a self, client: StoredClient) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move {
            self.state
                .lock()
                .clients
                .insert(client.client_id.clone(), client);
            Ok(())
        })
    }

    fn find_client<'a>(
        &'a self,
        client_id: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredClient>> {
        Box::pin(async move { Ok(self.state.lock().clients.get(client_id).cloned()) })
    }

    fn list_backchannel_logout_clients(&self) -> ProviderStoreFuture<'_, Vec<StoredClient>> {
        Box::pin(async move { Ok(self.list_backchannel_logout_clients_sync()) })
    }

    fn save_auth_code<'a>(&'a self, code: StoredAuthCode) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move {
            self.state
                .lock()
                .auth_codes
                .insert(code.code_hash.clone(), code);
            Ok(())
        })
    }

    fn consume_auth_code<'a>(
        &'a self,
        code_hash: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, AuthCodeConsumeResult> {
        Box::pin(async move {
            let mut state = self.state.lock();
            let Some(record) = state.auth_codes.get_mut(code_hash) else {
                return Ok(AuthCodeConsumeResult::NotFound);
            };
            if record.consumed_at.is_some() {
                let grant_id = record.grant_id.clone();
                let client_id = record.client_id.clone();
                let subject = record.subject.clone();
                revoke_grant_locked(&mut state, &grant_id, now);
                return Ok(AuthCodeConsumeResult::Replayed {
                    grant_id,
                    client_id,
                    subject,
                });
            }
            if record.expires_at <= now {
                return Ok(AuthCodeConsumeResult::Expired);
            }
            record.consumed_at = Some(now);
            Ok(AuthCodeConsumeResult::Consumed(Box::new(record.clone())))
        })
    }

    fn save_token<'a>(&'a self, token: StoredToken) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move {
            self.state
                .lock()
                .tokens
                .insert(token.token_hash.clone(), token);
            Ok(())
        })
    }

    fn find_token<'a>(
        &'a self,
        token_hash: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredToken>> {
        Box::pin(async move { Ok(self.state.lock().tokens.get(token_hash).cloned()) })
    }

    fn consume_refresh_token<'a>(
        &'a self,
        token_hash: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, RefreshConsumeResult> {
        Box::pin(async move {
            let mut state = self.state.lock();
            let Some(record) = state.tokens.get_mut(token_hash) else {
                return Ok(RefreshConsumeResult::NotFound);
            };
            if record.token_kind != StoredTokenKind::Refresh {
                return Ok(RefreshConsumeResult::NotFound);
            }
            if record.consumed_at.is_some() {
                let family_id = record.family_id.clone();
                let client_id = record.client_id.clone();
                let subject = record.subject.clone();
                revoke_family_locked(&mut state, &family_id, now);
                return Ok(RefreshConsumeResult::Replayed {
                    family_id,
                    client_id,
                    subject,
                });
            }
            if record.revoked_at.is_some() {
                return Ok(RefreshConsumeResult::Revoked);
            }
            if record.expires_at <= now {
                return Ok(RefreshConsumeResult::Expired);
            }
            record.consumed_at = Some(now);
            Ok(RefreshConsumeResult::Consumed(Box::new(record.clone())))
        })
    }

    fn revoke_token<'a>(&'a self, token_hash: &'a str, now: i64) -> ProviderStoreFuture<'a, bool> {
        Box::pin(async move {
            let mut state = self.state.lock();
            let Some(record) = state.tokens.get_mut(token_hash) else {
                return Ok(false);
            };
            if record.revoked_at.is_none() {
                record.revoked_at = Some(now);
                return Ok(true);
            }
            Ok(false)
        })
    }

    fn revoke_grant<'a>(&'a self, grant_id: &'a str, now: i64) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { Ok(revoke_grant_locked(&mut self.state.lock(), grant_id, now)) })
    }

    fn revoke_family<'a>(&'a self, family_id: &'a str, now: i64) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { Ok(revoke_family_locked(&mut self.state.lock(), family_id, now)) })
    }

    fn active_clients_for_subject<'a>(
        &'a self,
        subject: &'a str,
        sid: Option<&'a str>,
    ) -> ProviderStoreFuture<'a, Vec<String>> {
        Box::pin(async move {
            let state = self.state.lock();
            let mut set = BTreeSet::new();
            for token in state.tokens.values() {
                if token.subject.as_deref() == Some(subject)
                    && sid.is_none_or(|expected| token.sid.as_deref() == Some(expected))
                {
                    set.insert(token.client_id.clone());
                }
            }
            for code in state.auth_codes.values() {
                if code.subject == subject
                    && sid.is_none_or(|expected| code.sid.as_deref() == Some(expected))
                {
                    set.insert(code.client_id.clone());
                }
            }
            Ok(set.into_iter().collect())
        })
    }

    fn save_consent<'a>(&'a self, consent: StoredConsent) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move {
            self.state.lock().consents.insert(
                (consent.subject.clone(), consent.client_id.clone()),
                consent,
            );
            Ok(())
        })
    }

    fn find_consent<'a>(
        &'a self,
        subject: &'a str,
        client_id: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredConsent>> {
        Box::pin(async move {
            Ok(self
                .state
                .lock()
                .consents
                .get(&(subject.to_owned(), client_id.to_owned()))
                .filter(|c| c.revoked_at.is_none())
                .cloned())
        })
    }

    fn save_device_code<'a>(&'a self, device: StoredDeviceCode) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move {
            self.save_device_sync(device);
            Ok(())
        })
    }

    fn find_device_by_user_code<'a>(
        &'a self,
        user_code_hash: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredDeviceCode>> {
        Box::pin(async move { Ok(self.find_device_sync(user_code_hash)) })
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
            Ok(self.approve_device_sync(
                user_code_hash,
                subject,
                sid,
                auth_time,
                acr,
                amr,
                tenant,
                now,
            ))
        })
    }

    fn deny_device_code<'a>(
        &'a self,
        user_code_hash: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, bool> {
        Box::pin(async move { Ok(self.deny_device_sync(user_code_hash, now)) })
    }

    fn poll_device_code<'a>(
        &'a self,
        device_code_hash: &'a str,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, DevicePollResult> {
        Box::pin(async move { Ok(self.poll_device_sync(device_code_hash, client_id, now)) })
    }

    fn enqueue_logout_delivery<'a>(
        &'a self,
        job: LogoutDeliveryJob,
    ) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move {
            self.enqueue_logout_sync(job);
            Ok(())
        })
    }

    fn due_logout_deliveries<'a>(
        &'a self,
        now: i64,
        limit: usize,
    ) -> ProviderStoreFuture<'a, Vec<LogoutDeliveryJob>> {
        Box::pin(async move { Ok(self.due_logouts_sync(now, limit)) })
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
            self.update_logout_sync(jti, status, attempts, next_attempt_at, last_error);
            Ok(())
        })
    }

    fn purge_expired<'a>(&'a self, before: i64) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { Ok(self.purge_expired_sync(before)) })
    }
}

fn revoke_grant_locked(state: &mut State, grant_id: &str, now: i64) -> u64 {
    let mut count = 0_u64;
    for token in state.tokens.values_mut() {
        if token.grant_id == grant_id && token.revoked_at.is_none() {
            token.revoked_at = Some(now);
            count += 1;
        }
    }
    count
}

fn revoke_family_locked(state: &mut State, family_id: &str, now: i64) -> u64 {
    let mut count = 0_u64;
    for token in state.tokens.values_mut() {
        if token.family_id == family_id && token.revoked_at.is_none() {
            token.revoked_at = Some(now);
            count += 1;
        }
    }
    count
}
