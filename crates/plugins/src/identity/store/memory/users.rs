//! `MemoryIdentityStore` 主体与识别标识内存操作实现（严格执行三把唯一锁与乐观锁）。

use super::credentials::check_credential_unique_locks;
use super::{MemoryIdentityStore, MemoryState};
use crate::identity::compat::{AuditActorStamp, UtcTimestamp, generate_security_stamp};
use crate::identity::error::IdentityError;
use crate::identity::model::{
    IdentityStatus, IdentityType, User, UserCredential, UserIdentity, UserKind, UserStatus,
};
use crate::identity::store::{PageResult, UserSortBy};

impl MemoryIdentityStore {
    pub(super) fn op_insert_user(&self, user: User) -> Result<User, IdentityError> {
        let mut guard = self.write_state()?;
        if guard.users.contains_key(&user.id) {
            return Err(IdentityError::Conflict("duplicate user id".to_owned()));
        }
        let dup_public = guard
            .users
            .values()
            .any(|u| u.realm_id == user.realm_id && u.public_id == user.public_id);
        if dup_public {
            return Err(IdentityError::Conflict(
                "uk_users_realm_public_id violated".to_owned(),
            ));
        }
        guard.users.insert(user.id, user.clone());
        Ok(user)
    }

    pub(super) fn op_register_account_atomic(
        &self,
        user: User,
        identity: UserIdentity,
        credential: Option<UserCredential>,
    ) -> Result<(User, UserIdentity), IdentityError> {
        if let Some(ref cred) = credential {
            cred.assert_lookup_invariant()
                .map_err(|msg| IdentityError::Configuration(msg.to_owned()))?;
        }
        let mut guard = self.write_state()?;
        if guard.users.contains_key(&user.id) {
            return Err(IdentityError::Conflict("duplicate user id".to_owned()));
        }
        if guard
            .users
            .values()
            .any(|u| u.realm_id == user.realm_id && u.public_id == user.public_id)
        {
            return Err(IdentityError::Conflict(
                "uk_users_realm_public_id violated".to_owned(),
            ));
        }
        check_identity_unique_locks(&guard, &identity, None)?;
        if let Some(ref cred) = credential {
            check_credential_unique_locks(&guard, cred, None)?;
        }
        guard.users.insert(user.id, user.clone());
        guard.identities.insert(identity.id, identity.clone());
        if let Some(cred) = credential {
            guard.credentials.insert(cred.id, cred);
        }
        Ok((user, identity))
    }

    pub(super) fn op_find_user_by_public_id(
        &self,
        realm_id: &str,
        public_id: &str,
    ) -> Result<Option<User>, IdentityError> {
        let guard = self.read_state()?;
        Ok(guard
            .users
            .values()
            .find(|u| u.realm_id == realm_id && u.public_id == public_id)
            .cloned())
    }

    pub(super) fn op_update_user(&self, mut user: User) -> Result<User, IdentityError> {
        let mut guard = self.write_state()?;
        let Some(existing) = guard.users.get(&user.id) else {
            return Err(IdentityError::NotFound("user not found".to_owned()));
        };
        if existing.lock_version != user.lock_version {
            return Err(IdentityError::Conflict(
                "user lock_version mismatch".to_owned(),
            ));
        }
        user.lock_version += 1;
        guard.users.insert(user.id, user.clone());
        Ok(user)
    }

    pub(super) fn op_list_users(
        &self,
        realm_id: Option<&str>,
        identifier_prefix: Option<&str>,
        sort: UserSortBy,
        offset: u64,
        limit: u64,
    ) -> Result<PageResult<User>, IdentityError> {
        let guard = self.read_state()?;
        let prefix_lower = identifier_prefix.map(|p| p.trim().to_ascii_lowercase());
        let mut items: Vec<User> = guard
            .users
            .values()
            .filter(|u| realm_id.is_none_or(|r| u.realm_id == r))
            .filter(|u| {
                let Some(ref prefix) = prefix_lower else {
                    return true;
                };
                guard.identities.values().any(|id| {
                    id.user_id == u.id
                        && id
                            .identifier_key
                            .as_deref()
                            .is_some_and(|k| k.to_ascii_lowercase().starts_with(prefix))
                })
            })
            .cloned()
            .collect();
        match sort {
            UserSortBy::IdAsc => items.sort_by_key(|u| u.id),
            UserSortBy::IdDesc => items.sort_by_key(|a| std::cmp::Reverse(a.id)),
            UserSortBy::CreatedAtDesc => {
                items.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)))
            }
            UserSortBy::IdentifierAsc => items.sort_by_key(|a| primary_key_of(&guard, a.id)),
        }
        let total = items.len() as u64;
        let paged = items
            .into_iter()
            .skip(offset as usize)
            .take(limit as usize)
            .collect();
        Ok(PageResult {
            items: paged,
            total,
        })
    }

    pub(super) fn op_count_users_by_status(
        &self,
        realm_id: &str,
        status: UserStatus,
    ) -> Result<u64, IdentityError> {
        let guard = self.read_state()?;
        let count = guard
            .users
            .values()
            .filter(|u| u.realm_id == realm_id && u.status == status && u.deleted_at.is_none())
            .count();
        Ok(count as u64)
    }

    pub(super) fn op_revoke_realm_all_before(
        &self,
        realm_id: &str,
        before: UtcTimestamp,
        reason: &str,
        actor: &AuditActorStamp,
    ) -> Result<u64, IdentityError> {
        let mut guard = self.write_state()?;
        let now = UtcTimestamp::now();
        let mut affected = 0u64;
        for user in guard.users.values_mut() {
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
        for session in guard.sessions.values_mut() {
            if session.realm_id == realm_id && session.revoked_at.is_none() {
                session.revoked_at = Some(now);
                session.revoked_reason = Some(reason.to_owned());
                session.active_single_device_key = None;
            }
        }
        Ok(affected)
    }

    pub(super) fn op_purge_expired_guests(
        &self,
        created_before: UtcTimestamp,
        batch_size: u64,
    ) -> Result<u64, IdentityError> {
        let mut guard = self.write_state()?;
        let now = UtcTimestamp::now();
        let target_ids: Vec<i64> = guard
            .users
            .values()
            .filter(|u| {
                u.kind == UserKind::Guest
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
        }
        Ok(target_ids.len() as u64)
    }

    pub(super) fn op_insert_identity(
        &self,
        identity: UserIdentity,
    ) -> Result<UserIdentity, IdentityError> {
        let mut guard = self.write_state()?;
        check_identity_unique_locks(&guard, &identity, None)?;
        guard.identities.insert(identity.id, identity.clone());
        Ok(identity)
    }

    pub(super) fn op_update_identity(
        &self,
        identity: UserIdentity,
    ) -> Result<UserIdentity, IdentityError> {
        let mut guard = self.write_state()?;
        if !guard.identities.contains_key(&identity.id) {
            return Err(IdentityError::NotFound("identity not found".to_owned()));
        }
        check_identity_unique_locks(&guard, &identity, Some(identity.id))?;
        guard.identities.insert(identity.id, identity.clone());
        Ok(identity)
    }

    pub(super) fn op_find_identity_by_key(
        &self,
        scope_key: &str,
        identity_type: &IdentityType,
        identifier_key: &str,
    ) -> Result<Option<UserIdentity>, IdentityError> {
        let guard = self.read_state()?;
        Ok(guard
            .identities
            .values()
            .find(|row| {
                row.scope_key == scope_key
                    && &row.identity_type == identity_type
                    && row.identifier_key.as_deref() == Some(identifier_key)
            })
            .cloned())
    }

    pub(super) fn op_find_identities_by_erased_hashes(
        &self,
        scope_key: &str,
        identity_type: &IdentityType,
        candidate_hashes: &[String],
    ) -> Result<Vec<UserIdentity>, IdentityError> {
        let guard = self.read_state()?;
        Ok(guard
            .identities
            .values()
            .filter(|row| {
                row.scope_key == scope_key
                    && &row.identity_type == identity_type
                    && (row
                        .erased_lock_hash
                        .as_ref()
                        .is_some_and(|h| candidate_hashes.contains(h))
                        || row
                            .erased_hash
                            .as_ref()
                            .is_some_and(|h| candidate_hashes.contains(h)))
            })
            .cloned()
            .collect())
    }

    pub(super) fn op_list_identities_by_user(
        &self,
        user_id: i64,
        status: Option<IdentityStatus>,
    ) -> Result<Vec<UserIdentity>, IdentityError> {
        let guard = self.read_state()?;
        Ok(guard
            .identities
            .values()
            .filter(|row| row.user_id == user_id && status.is_none_or(|st| row.status == st))
            .cloned()
            .collect())
    }
}

fn primary_key_of(state: &MemoryState, user_id: i64) -> String {
    state
        .identities
        .values()
        .find(|i| i.user_id == user_id && i.is_primary)
        .and_then(|i| i.identifier_key.clone())
        .unwrap_or_default()
}

fn check_identity_unique_locks(
    state: &MemoryState,
    candidate: &UserIdentity,
    skip_id: Option<i64>,
) -> Result<(), IdentityError> {
    for row in state.identities.values() {
        if skip_id == Some(row.id) {
            continue;
        }
        if candidate.identifier_key.is_some()
            && row.scope_key == candidate.scope_key
            && row.identity_type == candidate.identity_type
            && row.identifier_key == candidate.identifier_key
        {
            return Err(IdentityError::IdentityAlreadyBound);
        }
        if candidate.erased_lock_hash.is_some()
            && row.scope_key == candidate.scope_key
            && row.identity_type == candidate.identity_type
            && row.erased_lock_hash == candidate.erased_lock_hash
        {
            return Err(IdentityError::Conflict(
                "uk_uid_scope_type_erased_lock violated".to_owned(),
            ));
        }
        if candidate.active_slot_key.is_some() && row.active_slot_key == candidate.active_slot_key {
            return Err(IdentityError::Conflict(
                "uk_uid_active_slot violated".to_owned(),
            ));
        }
    }
    Ok(())
}
