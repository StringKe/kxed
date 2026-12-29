//! `MemoryIdentityStore` 全 Realm 应急撤权与分批游客清理。

use super::MemoryIdentityStore;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp, generate_security_stamp};
use crate::identity::error::IdentityError;
use crate::identity::model::{CredentialStatus, CredentialType, UserKind};

impl MemoryIdentityStore {
    pub(super) fn op_revoke_realm_all_before(
        &self,
        realm_id: &str,
        before: UtcTimestamp,
        reason: &str,
        actor: &AuditActorStamp,
    ) -> Result<u64, IdentityError> {
        let mut guard = self.write_state()?;
        let state = &mut *guard;
        let now = UtcTimestamp::now();
        let mut affected = 0u64;
        for user in state.users.values_mut() {
            if user.realm_id == realm_id && user.deleted_at.is_none() {
                user.revoked_before_at = Some(before);
                user.security_stamp =
                    generate_security_stamp().map_err(IdentityError::unavailable)?;
                user.updated_at = now;
                user.updated_by_id = actor.actor_id;
                user.updated_by_type = actor.actor_type.clone();
                user.lock_version += 1;
                affected += 1;
            }
        }
        for session in state.sessions.values_mut() {
            if session.realm_id == realm_id && session.revoked_at.is_none() {
                session.revoked_at = Some(now);
                session.revoked_reason = Some(reason.to_owned());
                session.active_single_device_key = None;
            }
        }
        for cred in state.credentials.values_mut() {
            if cred.credential_type == CredentialType::ApiKey
                && cred.status == CredentialStatus::Active
                && state
                    .users
                    .get(&cred.user_id)
                    .is_some_and(|u| u.realm_id == realm_id)
            {
                cred.status = CredentialStatus::Revoked;
                cred.revoked_at = Some(now);
                cred.lookup_hash = None;
                cred.updated_at = now;
                cred.updated_by_id = actor.actor_id;
                cred.updated_by_type = actor.actor_type.clone();
            }
        }
        Ok(affected)
    }

    pub(super) fn op_purge_expired_guests(
        &self,
        realm_id: &str,
        created_before: UtcTimestamp,
        batch_size: u64,
    ) -> Result<u64, IdentityError> {
        let mut guard = self.write_state()?;
        let now = UtcTimestamp::now();
        let target_ids: Vec<i64> = guard
            .users
            .values()
            .filter(|u| {
                u.realm_id == realm_id
                    && u.kind == UserKind::Guest
                    && u.created_at < created_before
                    && !guard
                        .sessions
                        .values()
                        .any(|s| s.user_id == u.id && s.revoked_at.is_none() && s.expires_at > now)
            })
            .take(batch_size as usize)
            .map(|u| u.id)
            .collect();
        for uid in &target_ids {
            guard.users.remove(uid);
            guard.sessions.retain(|_, s| s.user_id != *uid);
            guard.identities.retain(|_, i| i.user_id != *uid);
            guard.credentials.retain(|_, c| c.user_id != *uid);
        }
        Ok(target_ids.len() as u64)
    }
}
