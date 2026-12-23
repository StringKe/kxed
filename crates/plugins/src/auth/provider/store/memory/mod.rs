mod admin;
mod device_logout;

use self::admin::{revoke_family_locked, revoke_grant_locked};
use super::{
    AuthCodeConsumeResult, DevicePollResult, OAuthProviderStore, ProviderStoreFuture,
    RefreshConsumeResult,
};
use crate::auth::provider::{
    LogoutDeliveryJob, LogoutDeliveryStatus, StoredAuthCode, StoredClient, StoredConsent,
    StoredDeviceCode, StoredToken,
};
use parking_lot::Mutex;
use std::collections::HashMap;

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
    pub(super) logout_leases: HashMap<String, (String, i64)>,
}

/// 进程内内存存储实现：单互斥锁保障全部授权码、刷新链与设备码状态转换的原子并发安全。
#[derive(Default)]
pub struct MemoryOAuthProviderStore {
    pub(super) state: Mutex<State>,
}

impl std::fmt::Debug for MemoryOAuthProviderStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MemoryOAuthProviderStore")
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

    fn list_clients(&self) -> ProviderStoreFuture<'_, Vec<StoredClient>> {
        Box::pin(async move { Ok(self.list_clients_sync()) })
    }

    fn delete_client<'a>(&'a self, client_id: &'a str) -> ProviderStoreFuture<'a, bool> {
        Box::pin(async move { Ok(self.delete_client_sync(client_id)) })
    }

    fn touch_client_used<'a>(
        &'a self,
        client_id: &'a str,
        secret_id: Option<&'a str>,
        now: i64,
    ) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move {
            self.touch_client_used_sync(client_id, secret_id, now);
            Ok(())
        })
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
        Box::pin(async move { Ok(self.consume_auth_code_sync(code_hash, now)) })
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
        Box::pin(async move { Ok(self.consume_refresh_sync(token_hash, now)) })
    }

    fn revoke_token<'a>(&'a self, token_hash: &'a str, now: i64) -> ProviderStoreFuture<'a, bool> {
        Box::pin(async move { Ok(self.revoke_token_sync(token_hash, now)) })
    }

    fn revoke_grant<'a>(&'a self, grant_id: &'a str, now: i64) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { Ok(revoke_grant_locked(&mut self.state.lock(), grant_id, now)) })
    }

    fn revoke_family<'a>(&'a self, family_id: &'a str, now: i64) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { Ok(revoke_family_locked(&mut self.state.lock(), family_id, now)) })
    }

    fn revoke_client_tokens<'a>(
        &'a self,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { Ok(self.revoke_client_tokens_sync(client_id, now)) })
    }

    fn revoke_client_subject_tokens<'a>(
        &'a self,
        client_id: &'a str,
        subject: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { Ok(self.revoke_client_subject_tokens_sync(client_id, subject, now)) })
    }

    fn list_client_tokens<'a>(
        &'a self,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, Vec<StoredToken>> {
        Box::pin(async move { Ok(self.list_client_tokens_sync(client_id, now)) })
    }

    fn list_client_active_subjects<'a>(
        &'a self,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, Vec<String>> {
        Box::pin(async move { Ok(self.list_client_active_subjects_sync(client_id, now)) })
    }

    fn active_clients_for_subject<'a>(
        &'a self,
        subject: &'a str,
        sid: Option<&'a str>,
    ) -> ProviderStoreFuture<'a, Vec<String>> {
        Box::pin(async move { Ok(self.active_clients_for_subject_sync(subject, sid)) })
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

    fn list_client_consents<'a>(
        &'a self,
        client_id: &'a str,
    ) -> ProviderStoreFuture<'a, Vec<StoredConsent>> {
        Box::pin(async move { Ok(self.list_client_consents_sync(client_id)) })
    }

    fn revoke_consent<'a>(
        &'a self,
        subject: &'a str,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, bool> {
        Box::pin(async move { Ok(self.revoke_consent_sync(subject, client_id, now)) })
    }

    fn revoke_client_consents<'a>(
        &'a self,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { Ok(self.revoke_client_consents_sync(client_id, now)) })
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
        let params = (
            user_code_hash,
            subject,
            sid,
            auth_time,
            acr,
            amr,
            tenant,
            now,
        );
        Box::pin(async move { Ok(self.approve_device_tuple(params)) })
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

    fn claim_due_logout_deliveries<'a>(
        &'a self,
        owner: &'a str,
        now: i64,
        until: i64,
        limit: usize,
    ) -> ProviderStoreFuture<'a, Vec<LogoutDeliveryJob>> {
        Box::pin(async move { Ok(self.claim_due_logouts_sync(owner, now, until, limit)) })
    }
    fn update_logout_delivery<'a>(
        &'a self,
        jti: &'a str,
        owner: &'a str,
        status: LogoutDeliveryStatus,
        attempts: u32,
        next: i64,
        err: Option<&'a str>,
    ) -> ProviderStoreFuture<'a, bool> {
        Box::pin(
            async move { Ok(self.update_logout_sync(jti, owner, status, attempts, next, err)) },
        )
    }
    fn has_expired<'a>(&'a self, before: i64) -> ProviderStoreFuture<'a, bool> {
        Box::pin(async move { Ok(self.has_expired_sync(before)) })
    }
    fn purge_expired<'a>(&'a self, before: i64) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { Ok(self.purge_expired_sync(before)) })
    }
    fn purge_expired_batch<'a>(
        &'a self,
        before: i64,
        limit: usize,
    ) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { Ok(self.purge_expired_batch_sync(before, limit)) })
    }
}
