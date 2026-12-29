//! 满冷静期恢复原账号、受控账号合并防环与 GDPR 只读隐私快照导出。

use super::IdentityService;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp, generate_security_stamp};
use crate::identity::config::ReRegistrationPolicy;
use crate::identity::error::IdentityError;
use crate::identity::events::IdentityEvent;
use crate::identity::model::{
    IdentityStatus, User, UserIdentity, UserMergeRecord, UserPrivacySnapshot, UserStatus,
};
use crate::identity::normalize::normalize_identifier;
use crate::identity::types::ReopenAccountRequest;
use std::time::Duration;

impl IdentityService {
    /// 满冷静期后经原身份验证（支持密钥轮换候选集）恢复原 `user_id`，并强制触发清权钩子。
    pub async fn reopen_erased_account(
        &self,
        req: ReopenAccountRequest,
    ) -> Result<User, IdentityError> {
        let rule = self
            .config
            .policy
            .rule_for_realm(&req.realm_id, &req.identity_type)
            .filter(|r| r.enabled)
            .ok_or_else(|| IdentityError::FeatureDisabled(req.identity_type.as_db_str()))?;
        let norm = normalize_identifier(&req.identity_type, &req.identifier)?;
        let scope_key = rule
            .scope
            .resolve(&req.realm_id, req.scope_override.as_deref());
        let candidates = self.candidate_erased_hashes(&scope_key, &req.identity_type, &norm.key);
        let matched_rows = self
            .store
            .find_identities_by_erased_hashes(&scope_key, &req.identity_type, &candidates)
            .await?;
        // 全局唯一范围下，同一标识可能先后在几个 Realm 删除过：任一被删账号的策略是 `Forbid` 就不能恢复。
        for row in &matched_rows {
            let owner = self.store.find_user_by_id(row.user_id).await?;
            let realm_id = owner.as_ref().map_or("", |u| u.realm_id.as_str());
            if self
                .config
                .policy
                .re_registration_policy_for(realm_id, &req.identity_type)
                == ReRegistrationPolicy::Forbid
            {
                return Err(IdentityError::IdentityRetired);
            }
        }
        let Some(mut id_row) = matched_rows
            .into_iter()
            .find(|r| r.erased_lock_hash.is_some() || r.status == IdentityStatus::Erased)
        else {
            // 禁止再注册的类型不靠报错区分「软删过」与「没有这个标识」。
            let policy = self
                .config
                .policy
                .re_registration_policy_for(&req.realm_id, &req.identity_type);
            return Err(match policy {
                ReRegistrationPolicy::Forbid => IdentityError::IdentityRetired,
                _ => IdentityError::NotFound("erased identity not found".to_owned()),
            });
        };
        let mut user = self
            .store
            .find_user_by_id(id_row.user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("erased user not found".to_owned()))?;
        let cooldown_days = match self
            .config
            .policy
            .re_registration_policy_for(&user.realm_id, &req.identity_type)
        {
            ReRegistrationPolicy::Forbid => return Err(IdentityError::IdentityRetired),
            ReRegistrationPolicy::ReopenOriginalAfterCooldown { cooldown_days }
            | ReRegistrationPolicy::AllowNewAccount { cooldown_days } => cooldown_days,
        };
        let reason_ok = user.status_reason.as_deref().is_some_and(|r| {
            self.config
                .policy
                .erasure
                .reopenable_reasons
                .iter()
                .any(|ok| ok == r)
        });
        if !reason_ok {
            return Err(IdentityError::Forbidden(
                "account status reason does not permit reopening".to_owned(),
            ));
        }

        let now = UtcTimestamp::now();
        let erased_at = user
            .erased_at
            .or(user.deleted_at)
            .unwrap_or(id_row.updated_at);
        let unlock_at = erased_at.checked_add(Duration::from_secs(cooldown_days * 86_400));
        if now < unlock_at {
            let rem_secs =
                ((unlock_at.as_unix_micros() - now.as_unix_micros()) / 1_000_000).max(1) as u64;
            return Err(IdentityError::AccountErasedRecently {
                retry_after_days: rem_secs.div_ceil(86_400),
            });
        }

        let from_soft_delete = user.deleted_at.is_some();
        id_row.identifier_key = Some(norm.key);
        id_row.identifier_raw = Some(norm.raw);
        id_row.erased_hash = None;
        id_row.erased_lock_hash = None;
        id_row.status = IdentityStatus::Active;
        id_row.is_primary = true;
        id_row.verified_at = Some(now);
        id_row.verified_source = Some(req.verified_source);
        id_row.active_slot_key = rule
            .single_active_per_user
            .then(|| UserIdentity::make_active_slot_key(user.id, &req.identity_type));
        id_row.deleted_at = None;
        id_row.deleted_by_id = None;
        id_row.deleted_by_type = None;
        id_row.updated_at = now;
        id_row.updated_by_id = req.actor.actor_id;
        id_row.updated_by_type = req.actor.actor_type.clone();
        self.store.update_identity(id_row).await?;

        user.status = UserStatus::Active;
        user.status_reason = None;
        user.erased_at = None;
        user.deleted_at = None;
        user.deleted_by_id = None;
        user.deleted_by_type = None;
        user.security_stamp = generate_security_stamp().map_err(IdentityError::unavailable)?;
        user.updated_at = now;
        user.updated_by_id = req.actor.actor_id;
        user.updated_by_type = req.actor.actor_type;
        let reopened = self.store.update_user(user).await?;

        self.hooks.on_reopen_clear_permissions(&reopened).await?;
        self.events.emit(&IdentityEvent::UserReopened {
            realm_id: reopened.realm_id.clone(),
            user_id: reopened.id,
            from_soft_delete,
            occurred_at: now,
        });
        Ok(reopened)
    }

    /// 受控账号合并（防自合并与环路，源主体置 `merged` 并吊销全部旧会话，凭据保留）。
    pub async fn merge_users(
        &self,
        from_user_id: i64,
        to_user_id: i64,
        evidence_type: &str,
        reason: &str,
        actor: &AuditActorStamp,
    ) -> Result<UserMergeRecord, IdentityError> {
        if !self.config.enable_merges_table {
            return Err(IdentityError::FeatureDisabled("user_merges".to_owned()));
        }
        if from_user_id == to_user_id {
            return Err(IdentityError::Conflict(
                "cannot merge user into itself".to_owned(),
            ));
        }
        let mut from_user = self
            .store
            .find_user_by_id(from_user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("source user not found".to_owned()))?;
        let to_user = self
            .store
            .find_user_by_id(to_user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("target user not found".to_owned()))?;
        if !from_user.is_operable()
            || !to_user.is_operable()
            || from_user.realm_id != to_user.realm_id
        {
            return Err(IdentityError::Conflict(
                "both source and target users must be active in the same realm".to_owned(),
            ));
        }
        let canonical_target = self.resolve_canonical_user_id(to_user_id).await?;
        if canonical_target == from_user_id {
            return Err(IdentityError::Conflict(
                "user merge cycle detected".to_owned(),
            ));
        }
        let now = UtcTimestamp::now();
        let merge = UserMergeRecord {
            id: kxed_utils::id::next_id_i64(),
            realm_id: from_user.realm_id.clone(),
            from_user_id,
            to_user_id: canonical_target,
            evidence_type: evidence_type.to_owned(),
            reason: reason.to_owned(),
            merged_at: now,
            created_by_id: actor.actor_id,
            created_by_type: actor.actor_type.clone(),
        };
        let saved = self.store.insert_user_merge(merge).await?;
        let _ = self
            .store
            .revoke_user_sessions(from_user_id, None, None, "account_merged", now)
            .await?;
        from_user.status = UserStatus::Merged;
        from_user.merged_into_user_id = Some(canonical_target);
        from_user.security_stamp = generate_security_stamp().map_err(IdentityError::unavailable)?;
        from_user.revoked_before_at = Some(now);
        from_user.updated_at = now;
        self.store.update_user(from_user).await?;
        self.events.emit(&IdentityEvent::UserMerged {
            realm_id: saved.realm_id.clone(),
            from_user_id,
            to_user_id: canonical_target,
            reason: reason.to_owned(),
            occurred_at: now,
        });
        Ok(saved)
    }

    /// 追踪历史合并链解析最终规范 `user_id`（最多 16 跳防死循环）。
    pub async fn resolve_canonical_user_id(&self, mut user_id: i64) -> Result<i64, IdentityError> {
        for _ in 0..16 {
            let Some(merge) = self.store.find_merge_by_from_user(user_id).await? else {
                return Ok(user_id);
            };
            user_id = merge.to_user_id;
        }
        Err(IdentityError::Conflict(
            "merge resolution exceeded max depth".to_owned(),
        ))
    }

    /// GDPR / 应用商店隐私合规只读数据快照导出（不含任何凭据哈希、密文或会话令牌）。
    pub async fn export_user_snapshot(
        &self,
        user_id: i64,
    ) -> Result<UserPrivacySnapshot, IdentityError> {
        let user = self
            .store
            .find_user_by_id(user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("user not found".to_owned()))?;
        let now = UtcTimestamp::now();
        let identities = self
            .store
            .list_identities_by_user(user_id, None)
            .await?
            .into_iter()
            .map(|i| i.to_view(false))
            .collect();
        let credentials = self
            .store
            .list_credentials_by_user(user_id, None, None)
            .await?
            .into_iter()
            .map(|c| c.to_view())
            .collect();
        let sessions = self
            .store
            .list_active_sessions_by_user(user_id, now)
            .await?
            .into_iter()
            .map(|s| s.to_view(None))
            .collect();
        let memberships = self.store.list_memberships_by_user(user_id).await?;
        let recent_auth_events = self.store.list_auth_events_by_user(user_id, 100).await?;
        Ok(UserPrivacySnapshot {
            exported_at: now,
            user: user.to_view(),
            identities,
            credentials,
            sessions,
            memberships,
            recent_auth_events,
        })
    }
}
