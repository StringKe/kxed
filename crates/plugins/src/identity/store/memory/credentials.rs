//! `MemoryIdentityStore` 凭据存储操作实现（强制执行 `lookup_hash` 安全不变量与双唯一锁）。

use super::{MemoryIdentityStore, MemoryState};
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::model::{CredentialStatus, CredentialType, UserCredential};

impl MemoryIdentityStore {
    pub(super) fn op_insert_credential(
        &self,
        credential: UserCredential,
    ) -> Result<UserCredential, IdentityError> {
        credential
            .assert_lookup_invariant()
            .map_err(|msg| IdentityError::Configuration(msg.to_owned()))?;
        let mut guard = self.write_state()?;
        check_credential_unique_locks(&guard, &credential, None)?;
        guard.credentials.insert(credential.id, credential.clone());
        Ok(credential)
    }

    pub(super) fn op_update_credential(
        &self,
        credential: UserCredential,
    ) -> Result<UserCredential, IdentityError> {
        credential
            .assert_lookup_invariant()
            .map_err(|msg| IdentityError::Configuration(msg.to_owned()))?;
        let mut guard = self.write_state()?;
        if !guard.credentials.contains_key(&credential.id) {
            return Err(IdentityError::NotFound("credential not found".to_owned()));
        }
        check_credential_unique_locks(&guard, &credential, Some(credential.id))?;
        guard.credentials.insert(credential.id, credential.clone());
        Ok(credential)
    }

    pub(super) fn op_find_credential_by_lookup(
        &self,
        credential_type: CredentialType,
        lookup_hash: &str,
    ) -> Result<Option<UserCredential>, IdentityError> {
        let guard = self.read_state()?;
        Ok(guard
            .credentials
            .values()
            .find(|c| {
                c.credential_type == credential_type
                    && c.lookup_hash.as_deref() == Some(lookup_hash)
            })
            .cloned())
    }

    pub(super) fn op_list_credentials_by_user(
        &self,
        user_id: i64,
        credential_type: Option<CredentialType>,
        status: Option<CredentialStatus>,
    ) -> Result<Vec<UserCredential>, IdentityError> {
        let guard = self.read_state()?;
        Ok(guard
            .credentials
            .values()
            .filter(|c| {
                c.user_id == user_id
                    && credential_type.is_none_or(|t| c.credential_type == t)
                    && status.is_none_or(|s| c.status == s)
            })
            .cloned()
            .collect())
    }

    pub(super) fn op_force_rotate_passwords_in_realm(
        &self,
        realm_id: &str,
        actor: &AuditActorStamp,
    ) -> Result<u64, IdentityError> {
        let mut guard = self.write_state()?;
        let now = UtcTimestamp::now();
        let realm_users: std::collections::HashSet<i64> = guard
            .users
            .values()
            .filter(|u| u.realm_id == realm_id && u.deleted_at.is_none())
            .map(|u| u.id)
            .collect();
        let mut count = 0u64;
        for cred in guard.credentials.values_mut() {
            if realm_users.contains(&cred.user_id)
                && cred.credential_type == CredentialType::Password
                && cred.status == CredentialStatus::Active
            {
                cred.is_must_rotate = true;
                cred.updated_at = now;
                cred.updated_by_id = actor.actor_id;
                cred.updated_by_type = actor.actor_type.clone();
                count += 1;
            }
        }
        Ok(count)
    }

    pub(super) fn op_list_active_encrypted_credentials(
        &self,
        after_id: i64,
        limit: u64,
    ) -> Result<Vec<UserCredential>, IdentityError> {
        let guard = self.read_state()?;
        Ok(guard
            .credentials
            .values()
            .filter(|c| {
                c.id > after_id && c.status == CredentialStatus::Active && c.secret_enc.is_some()
            })
            .take(limit as usize)
            .cloned()
            .collect())
    }
}

pub(super) fn check_credential_unique_locks(
    state: &MemoryState,
    candidate: &UserCredential,
    skip_id: Option<i64>,
) -> Result<(), IdentityError> {
    for row in state.credentials.values() {
        if skip_id == Some(row.id) {
            continue;
        }
        if candidate.active_singleton_key.is_some()
            && row.active_singleton_key == candidate.active_singleton_key
        {
            return Err(IdentityError::Conflict(
                "uk_ucred_singleton violated".to_owned(),
            ));
        }
        if candidate.lookup_hash.is_some()
            && row.credential_type == candidate.credential_type
            && row.lookup_hash == candidate.lookup_hash
        {
            return Err(IdentityError::Conflict(
                "uk_ucred_lookup violated".to_owned(),
            ));
        }
    }
    Ok(())
}
