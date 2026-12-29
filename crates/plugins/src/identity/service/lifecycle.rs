//! 主体删除/注销（3 档再注册策略）与停用/封禁/软删恢复清权状态机。

use super::IdentityService;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp, generate_security_stamp};
use crate::identity::config::{DeleteMode, ReRegistrationPolicy};
use crate::identity::error::IdentityError;
use crate::identity::events::IdentityEvent;
use crate::identity::model::{CredentialStatus, CredentialType, IdentityStatus, User, UserStatus};
use crate::identity::types::DeleteAccountRequest;

impl IdentityService {
    /// 删除或自助注销账号：严格按每个 `identity_type` 的 3 档 `ReRegistrationPolicy` 处理盲索引与锁列，吊销全部凭据与会话。
    pub async fn delete_or_erase_account(
        &self,
        req: DeleteAccountRequest,
    ) -> Result<User, IdentityError> {
        let mut user = self
            .store
            .find_user_by_id(req.user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("user not found".to_owned()))?;
        let mode = req
            .mode
            .unwrap_or(self.config.policy.erasure.default_delete_mode);
        if mode == DeleteMode::EraseAnonymize && !self.config.policy.erasure.self_service_enabled {
            return Err(IdentityError::FeatureDisabled(
                "self_service_erasure".to_owned(),
            ));
        }
        if user.status == UserStatus::Banned {
            return Err(IdentityError::Forbidden(
                "banned account cannot be self-erased".to_owned(),
            ));
        }
        self.hooks.before_erase_user(&user).await?;
        let now = UtcTimestamp::now();

        let revoked_sessions = self
            .store
            .revoke_user_sessions(user.id, None, None, "account_erased", now)
            .await?;
        if revoked_sessions > 0 {
            self.metrics
                .record_session_revoked(&user.realm_id, "account_erased", revoked_sessions);
        }

        let creds = self
            .store
            .list_credentials_by_user(user.id, None, None)
            .await?;
        for mut cred in creds {
            cred.status = CredentialStatus::Revoked;
            cred.secret_hash = None;
            cred.secret_enc = None;
            cred.active_singleton_key = None;
            cred.lookup_hash = None;
            cred.revoked_at = Some(now);
            cred.updated_at = now;
            cred.updated_by_id = req.actor.actor_id;
            cred.updated_by_type = req.actor.actor_type.clone();
            self.store.update_credential(cred).await?;
        }

        let identities = self.store.list_identities_by_user(user.id, None).await?;
        for mut id_row in identities {
            let policy = self
                .config
                .policy
                .re_registration_policy_for(&user.realm_id, &id_row.identity_type);
            id_row.active_slot_key = None;
            id_row.is_primary = false;
            id_row.updated_at = now;
            id_row.updated_by_id = req.actor.actor_id;
            id_row.updated_by_type = req.actor.actor_type.clone();
            if let Some(key) = id_row.identifier_key.clone() {
                let hash = self.compute_erased_hash(&id_row.scope_key, &id_row.identity_type, &key);
                match (mode, policy) {
                    (DeleteMode::SoftDelete, ReRegistrationPolicy::Forbid) => {
                        id_row.status = IdentityStatus::Unbound;
                        id_row.deleted_at = Some(now);
                        id_row.deleted_by_id = req.actor.actor_id;
                        id_row.deleted_by_type = req.actor.actor_type.clone();
                    }
                    (_, ReRegistrationPolicy::Forbid)
                    | (_, ReRegistrationPolicy::ReopenOriginalAfterCooldown { .. }) => {
                        id_row.erased_hash = Some(hash.clone());
                        id_row.erased_lock_hash = Some(hash);
                        id_row.identifier_key = None;
                        id_row.identifier_raw = None;
                        id_row.meta_json = None;
                        id_row.status = IdentityStatus::Erased;
                        if mode == DeleteMode::SoftDelete {
                            id_row.deleted_at = Some(now);
                            id_row.deleted_by_id = req.actor.actor_id;
                            id_row.deleted_by_type = req.actor.actor_type.clone();
                        }
                    }
                    (_, ReRegistrationPolicy::AllowNewAccount { cooldown_days }) => {
                        id_row.erased_hash = Some(hash.clone());
                        id_row.erased_lock_hash = (cooldown_days > 0).then_some(hash);
                        id_row.identifier_key = None;
                        id_row.identifier_raw = None;
                        id_row.meta_json = None;
                        id_row.status = IdentityStatus::Erased;
                        if mode == DeleteMode::SoftDelete {
                            id_row.deleted_at = Some(now);
                            id_row.deleted_by_id = req.actor.actor_id;
                            id_row.deleted_by_type = req.actor.actor_type.clone();
                        }
                    }
                }
            }
            self.store.update_identity(id_row).await?;
        }

        let previous = user.status;
        user.security_stamp = generate_security_stamp().map_err(IdentityError::unavailable)?;
        user.revoked_before_at = Some(now);
        user.status_reason = Some(req.reason.clone());
        user.updated_at = now;
        user.updated_by_id = req.actor.actor_id;
        user.updated_by_type = req.actor.actor_type.clone();
        match mode {
            DeleteMode::EraseAnonymize => {
                user.status = UserStatus::Erased;
                user.erased_at = Some(now);
            }
            DeleteMode::SoftDelete => {
                user.status = UserStatus::Deleted;
                user.deleted_at = Some(now);
                user.deleted_by_id = req.actor.actor_id;
                user.deleted_by_type = req.actor.actor_type.clone();
            }
        }
        let updated = self.store.update_user(user).await?;
        match mode {
            DeleteMode::EraseAnonymize => {
                self.events.emit(&IdentityEvent::UserErased {
                    realm_id: updated.realm_id.clone(),
                    user_id: updated.id,
                    reason: Some(req.reason),
                    occurred_at: now,
                });
            }
            DeleteMode::SoftDelete => {
                self.events.emit(&IdentityEvent::UserDeleted {
                    realm_id: updated.realm_id.clone(),
                    user_id: updated.id,
                    reason: Some(req.reason),
                    occurred_at: now,
                });
            }
        }
        self.events.emit(&IdentityEvent::UserStatusChanged {
            realm_id: updated.realm_id.clone(),
            user_id: updated.id,
            previous,
            current: updated.status,
            reason: updated.status_reason.clone(),
            occurred_at: now,
        });
        Ok(updated)
    }

    /// 停用/封禁/恢复主体状态：停用与封禁立即轮换安全戳、吊销全部会话与 API Key；恢复软删自动清权。
    pub async fn set_user_status(
        &self,
        user_id: i64,
        target_status: UserStatus,
        reason: Option<String>,
        actor: &AuditActorStamp,
    ) -> Result<User, IdentityError> {
        let mut user = self
            .store
            .find_user_by_id(user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("user not found".to_owned()))?;
        let previous = user.status;
        let was_soft_deleted = user.deleted_at.is_some();
        let now = UtcTimestamp::now();

        user.status = target_status;
        user.status_reason = reason.clone();
        user.updated_at = now;
        user.updated_by_id = actor.actor_id;
        user.updated_by_type = actor.actor_type.clone();
        if !target_status.is_active() {
            user.security_stamp = generate_security_stamp().map_err(IdentityError::unavailable)?;
            user.revoked_before_at = Some(now);
            let _ = self
                .store
                .revoke_user_sessions(user.id, None, None, "user_disabled", now)
                .await?;
            let api_keys = self
                .store
                .list_credentials_by_user(
                    user.id,
                    Some(CredentialType::ApiKey),
                    Some(CredentialStatus::Active),
                )
                .await?;
            for mut key in api_keys {
                key.status = CredentialStatus::Revoked;
                key.revoked_at = Some(now);
                key.updated_at = now;
                self.store.update_credential(key).await?;
            }
        } else if was_soft_deleted {
            user.deleted_at = None;
            user.deleted_by_id = None;
            user.deleted_by_type = None;
            user.security_stamp = generate_security_stamp().map_err(IdentityError::unavailable)?;
        }
        let updated = self.store.update_user(user).await?;
        if target_status.is_active() && was_soft_deleted {
            self.hooks.on_reopen_clear_permissions(&updated).await?;
            self.events.emit(&IdentityEvent::UserReopened {
                realm_id: updated.realm_id.clone(),
                user_id: updated.id,
                from_soft_delete: true,
                occurred_at: now,
            });
        }
        self.events.emit(&IdentityEvent::UserStatusChanged {
            realm_id: updated.realm_id.clone(),
            user_id: updated.id,
            previous,
            current: target_status,
            reason,
            occurred_at: now,
        });
        Ok(updated)
    }
}
