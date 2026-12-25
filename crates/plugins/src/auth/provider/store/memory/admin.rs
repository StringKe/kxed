use super::{MemoryOAuthProviderStore, State};
use crate::auth::provider::{
    AuthCodeConsumeResult, RefreshConsumeResult, StoredClient, StoredConsent, StoredToken,
    StoredTokenKind,
};
use std::collections::BTreeSet;

impl MemoryOAuthProviderStore {
    pub(super) fn consume_auth_code_sync(
        &self,
        code_hash: &str,
        now: i64,
    ) -> AuthCodeConsumeResult {
        let mut state = self.state.lock();
        let Some(record) = state.auth_codes.get_mut(code_hash) else {
            return AuthCodeConsumeResult::NotFound;
        };
        if record.consumed_at.is_some() {
            let (grant_id, client_id, subject) = (
                record.grant_id.clone(),
                record.client_id.clone(),
                record.subject.clone(),
            );
            revoke_grant_locked(&mut state, &grant_id, now);
            return AuthCodeConsumeResult::Replayed {
                grant_id,
                client_id,
                subject,
            };
        }
        if record.expires_at <= now {
            return AuthCodeConsumeResult::Expired;
        }
        record.consumed_at = Some(now);
        AuthCodeConsumeResult::Consumed(Box::new(record.clone()))
    }

    pub(super) fn consume_refresh_sync(&self, token_hash: &str, now: i64) -> RefreshConsumeResult {
        let mut state = self.state.lock();
        let Some(record) = state.tokens.get_mut(token_hash) else {
            return RefreshConsumeResult::NotFound;
        };
        if record.token_kind != StoredTokenKind::Refresh {
            return RefreshConsumeResult::NotFound;
        }
        if record.consumed_at.is_some() {
            let (family_id, client_id, subject) = (
                record.family_id.clone(),
                record.client_id.clone(),
                record.subject.clone(),
            );
            revoke_family_locked(&mut state, &family_id, now);
            return RefreshConsumeResult::Replayed {
                family_id,
                client_id,
                subject,
            };
        }
        if record.revoked_at.is_some() {
            return RefreshConsumeResult::Revoked;
        }
        if record.expires_at <= now {
            return RefreshConsumeResult::Expired;
        }
        record.consumed_at = Some(now);
        RefreshConsumeResult::Consumed(Box::new(record.clone()))
    }

    pub(super) fn revoke_token_sync(&self, token_hash: &str, now: i64) -> bool {
        let mut state = self.state.lock();
        let Some(record) = state.tokens.get_mut(token_hash) else {
            return false;
        };
        if record.revoked_at.is_none() {
            record.revoked_at = Some(now);
            return true;
        }
        false
    }

    pub(super) fn list_clients_sync(&self) -> Vec<StoredClient> {
        let mut list: Vec<StoredClient> = self.state.lock().clients.values().cloned().collect();
        list.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| a.client_id.cmp(&b.client_id))
        });
        list
    }

    pub(super) fn delete_client_sync(&self, client_id: &str) -> bool {
        let mut state = self.state.lock();
        let removed = state.clients.remove(client_id).is_some();
        if removed {
            state.tokens.retain(|_, t| t.client_id != client_id);
            state.consents.retain(|(_, cid), _| cid != client_id);
            state.auth_codes.retain(|_, c| c.client_id != client_id);
        }
        removed
    }

    pub(super) fn touch_client_used_sync(
        &self,
        client_id: &str,
        secret_id: Option<&str>,
        now: i64,
    ) {
        let mut state = self.state.lock();
        let Some(client) = state.clients.get_mut(client_id) else {
            return;
        };
        client.last_used_at = Some(now);
        if let Some(target_id) = secret_id {
            for secret in &mut client.secrets {
                if secret.id == target_id {
                    secret.last_used_at = Some(now);
                }
            }
        }
    }

    pub(super) fn revoke_client_tokens_sync(&self, client_id: &str, now: i64) -> u64 {
        let mut state = self.state.lock();
        let mut count = 0_u64;
        for token in state.tokens.values_mut() {
            if token.client_id == client_id && token.revoked_at.is_none() {
                token.revoked_at = Some(now);
                count += 1;
            }
        }
        count
    }

    pub(super) fn revoke_client_subject_tokens_sync(
        &self,
        client_id: &str,
        subject: &str,
        now: i64,
    ) -> u64 {
        let mut state = self.state.lock();
        let mut count = 0_u64;
        for token in state.tokens.values_mut() {
            if token.client_id == client_id
                && token.subject.as_deref() == Some(subject)
                && token.revoked_at.is_none()
            {
                token.revoked_at = Some(now);
                count += 1;
            }
        }
        count
    }

    pub(super) fn list_client_tokens_sync(&self, client_id: &str, now: i64) -> Vec<StoredToken> {
        let mut out: Vec<StoredToken> = self
            .state
            .lock()
            .tokens
            .values()
            .filter(|t| t.client_id == client_id && t.is_active(now))
            .cloned()
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.issued_at));
        out
    }

    pub(super) fn list_client_consents_sync(&self, client_id: &str) -> Vec<StoredConsent> {
        let mut out: Vec<StoredConsent> = self
            .state
            .lock()
            .consents
            .values()
            .filter(|c| c.client_id == client_id && c.revoked_at.is_none())
            .cloned()
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
        out
    }

    pub(super) fn revoke_consent_sync(&self, subject: &str, client_id: &str, now: i64) -> bool {
        let mut state = self.state.lock();
        let Some(consent) = state
            .consents
            .get_mut(&(subject.to_owned(), client_id.to_owned()))
        else {
            return false;
        };
        if consent.revoked_at.is_none() {
            consent.revoked_at = Some(now);
            consent.updated_at = now;
            return true;
        }
        false
    }

    pub(super) fn revoke_client_consents_sync(&self, client_id: &str, now: i64) -> u64 {
        let mut state = self.state.lock();
        let mut count = 0_u64;
        for consent in state.consents.values_mut() {
            if consent.client_id == client_id && consent.revoked_at.is_none() {
                consent.revoked_at = Some(now);
                consent.updated_at = now;
                count += 1;
            }
        }
        count
    }

    pub(super) fn list_client_active_subjects_sync(
        &self,
        client_id: &str,
        now: i64,
    ) -> Vec<String> {
        let state = self.state.lock();
        let mut subjects = BTreeSet::new();
        for token in state.tokens.values() {
            if token.client_id == client_id
                && token.is_active(now)
                && let Some(sub) = &token.subject
            {
                subjects.insert(sub.clone());
            }
        }
        for consent in state.consents.values() {
            if consent.client_id == client_id && consent.revoked_at.is_none() {
                subjects.insert(consent.subject.clone());
            }
        }
        subjects.into_iter().collect()
    }

    pub(super) fn active_clients_for_subject_sync(
        &self,
        subject: &str,
        sid: Option<&str>,
    ) -> Vec<String> {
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
        set.into_iter().collect()
    }
}

pub(super) fn revoke_grant_locked(state: &mut State, grant_id: &str, now: i64) -> u64 {
    let mut count = 0_u64;
    for token in state.tokens.values_mut() {
        if token.grant_id == grant_id && token.revoked_at.is_none() {
            token.revoked_at = Some(now);
            count += 1;
        }
    }
    count
}

pub(super) fn revoke_family_locked(state: &mut State, family_id: &str, now: i64) -> u64 {
    let mut count = 0_u64;
    for token in state.tokens.values_mut() {
        if token.family_id == family_id && token.revoked_at.is_none() {
            token.revoked_at = Some(now);
            count += 1;
        }
    }
    count
}
