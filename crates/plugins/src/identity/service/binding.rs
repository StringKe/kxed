//! 身份绑定/解绑（保底与主标识顺延）/换绑、改密/重置密码、偏好更新与一键全 Realm 应急撤权。

use super::IdentityService;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::events::IdentityEvent;
use crate::identity::model::{IdentityStatus, UserIdentity};
use crate::identity::normalize::normalize_identifier;
use crate::identity::types::{BindIdentityRequest, RebindIdentityRequest};

impl IdentityService {
    /// 为已有主体绑定新识别标识：拒绝跨主体抢占，本人历史 `unbound` 行可恢复原行。
    pub async fn bind_identity(
        &self,
        req: BindIdentityRequest,
    ) -> Result<UserIdentity, IdentityError> {
        let user = self
            .store
            .find_user_by_id(req.user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("user not found".to_owned()))?;
        if !user.is_operable() {
            return Err(IdentityError::Forbidden("user is not active".to_owned()));
        }
        let rule = self
            .config
            .policy
            .rule_for_realm(&user.realm_id, &req.identity_type)
            .filter(|r| r.enabled)
            .ok_or_else(|| IdentityError::FeatureDisabled(req.identity_type.as_db_str()))?;
        let norm = normalize_identifier(&req.identity_type, &req.identifier)?;
        self.hooks.before_bind_identity(&user, &req).await?;
        let scope_key = rule
            .scope
            .resolve(&user.realm_id, req.scope_override.as_deref());
        let now = UtcTimestamp::now();
        let verified_source = req.verified.then_some(req.verified_source).flatten();

        if let Some(mut existing) = self
            .store
            .find_identity_by_key(&scope_key, &req.identity_type, &norm.key)
            .await?
        {
            if existing.user_id != user.id {
                return Err(IdentityError::IdentityAlreadyBound);
            }
            if existing.status == IdentityStatus::Active {
                if req.verified && existing.verified_at.is_none() {
                    existing.verified_at = Some(now);
                    existing.verified_source = verified_source;
                    existing.updated_at = now;
                    existing.updated_by_id = req.actor.actor_id;
                    existing.updated_by_type = req.actor.actor_type.clone();
                    return self.store.update_identity(existing).await;
                }
                return Ok(existing);
            }
            // 本人曾解绑的旧行：恢复原行并重新占槽位；未验证重绑不得沿用旧验证态。
            existing.status = IdentityStatus::Active;
            existing.unbound_at = None;
            existing.identifier_raw = Some(norm.raw.clone());
            existing.verified_at = req.verified.then_some(now);
            existing.verified_source = verified_source;
            existing.active_slot_key = rule
                .single_active_per_user
                .then(|| UserIdentity::make_active_slot_key(user.id, &req.identity_type));
            existing.updated_at = now;
            existing.updated_by_id = req.actor.actor_id;
            existing.updated_by_type = req.actor.actor_type.clone();
            let restored = self.store.update_identity(existing).await?;
            self.record_auth_event(
                &user.realm_id,
                Some(user.id),
                None,
                "identity_bound",
                Some(&req.identity_type),
                Some(&norm.raw),
                None,
                None,
                None,
            )
            .await;
            self.events.emit(&IdentityEvent::IdentityBound {
                realm_id: user.realm_id,
                user_id: user.id,
                identity_type: req.identity_type,
                scope_key,
                occurred_at: now,
            });
            return Ok(restored);
        }

        self.enforce_re_registration_policy(&scope_key, &req.identity_type, &norm.key)
            .await?;

        let active_list = self
            .store
            .list_identities_by_user(user.id, Some(IdentityStatus::Active))
            .await?;
        let is_primary = req.set_primary || active_list.is_empty();
        if req.set_primary {
            for mut other in active_list {
                if other.is_primary {
                    other.is_primary = false;
                    other.updated_at = now;
                    self.store.update_identity(other).await?;
                }
            }
        }
        let identity = UserIdentity {
            id: kxed_utils::id::next_id_i64(),
            user_id: user.id,
            scope_key: scope_key.clone(),
            identity_type: req.identity_type.clone(),
            identifier_key: Some(norm.key),
            identifier_raw: Some(norm.raw.clone()),
            erased_hash: None,
            erased_lock_hash: None,
            is_primary,
            verified_at: req.verified.then_some(now),
            verified_source,
            status: IdentityStatus::Active,
            unbound_at: None,
            active_slot_key: rule
                .single_active_per_user
                .then(|| UserIdentity::make_active_slot_key(user.id, &req.identity_type)),
            meta_json: None,
            created_at: now,
            created_by_id: req.actor.actor_id,
            created_by_type: req.actor.actor_type.clone(),
            updated_at: now,
            updated_by_id: req.actor.actor_id,
            updated_by_type: req.actor.actor_type,
            deleted_at: None,
            deleted_by_id: None,
            deleted_by_type: None,
        };
        let inserted = self.store.insert_identity(identity).await?;
        self.record_auth_event(
            &user.realm_id,
            Some(user.id),
            None,
            "identity_bound",
            Some(&req.identity_type),
            Some(&norm.raw),
            None,
            None,
            None,
        )
        .await;
        self.events.emit(&IdentityEvent::IdentityBound {
            realm_id: user.realm_id,
            user_id: user.id,
            identity_type: req.identity_type,
            scope_key,
            occurred_at: now,
        });
        Ok(inserted)
    }

    /// 解绑识别标识：强制保底至少 1 条生效身份、不释放 `uk_uid_scope_type_key`、仅置空 `active_slot_key` 并自动顺延主标识。
    pub async fn unbind_identity(
        &self,
        user_id: i64,
        identity_id: i64,
        actor: &AuditActorStamp,
    ) -> Result<UserIdentity, IdentityError> {
        let user = self
            .store
            .find_user_by_id(user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("user not found".to_owned()))?;
        let mut active = self
            .store
            .list_identities_by_user(user_id, Some(IdentityStatus::Active))
            .await?;
        let Some(pos) = active.iter().position(|row| row.id == identity_id) else {
            return Err(IdentityError::NotFound(
                "active identity not found".to_owned(),
            ));
        };
        if active.len() <= 1 {
            return Err(IdentityError::LastIdentityCannotUnbind);
        }
        self.hooks
            .before_unbind_identity(&user, &active[pos], actor)
            .await?;
        let now = UtcTimestamp::now();
        let mut target = active.remove(pos);
        let was_primary = target.is_primary;
        target.status = IdentityStatus::Unbound;
        target.unbound_at = Some(now);
        target.is_primary = false;
        target.active_slot_key = None;
        target.updated_at = now;
        target.updated_by_id = actor.actor_id;
        target.updated_by_type = actor.actor_type.clone();
        let updated = self.store.update_identity(target).await?;

        if was_primary {
            active.sort_by_key(|row| (row.created_at, row.id));
            if let Some(mut next_primary) = active.into_iter().next() {
                next_primary.is_primary = true;
                next_primary.updated_at = now;
                next_primary.updated_by_id = actor.actor_id;
                next_primary.updated_by_type = actor.actor_type.clone();
                self.store.update_identity(next_primary).await?;
            }
        }
        self.record_auth_event(
            &user.realm_id,
            Some(user_id),
            None,
            "identity_unbound",
            Some(&updated.identity_type),
            updated.identifier_raw.as_deref(),
            None,
            None,
            None,
        )
        .await;
        self.events.emit(&IdentityEvent::IdentityUnbound {
            realm_id: user.realm_id,
            user_id,
            identity_type: updated.identity_type.clone(),
            scope_key: updated.scope_key.clone(),
            occurred_at: now,
        });
        Ok(updated)
    }

    /// 换绑同类型标识：释放旧行 `active_slot_key`（仍保留 `uk_uid_scope_type_key` 防他人接管）并绑定已验证新标识。
    pub async fn rebind_identity(
        &self,
        req: RebindIdentityRequest,
    ) -> Result<UserIdentity, IdentityError> {
        let active = self
            .store
            .list_identities_by_user(req.user_id, Some(IdentityStatus::Active))
            .await?;
        let old = active
            .into_iter()
            .find(|row| row.identity_type == req.identity_type);
        let was_primary = old.as_ref().is_some_and(|o| o.is_primary);
        let now = UtcTimestamp::now();
        if let Some(mut old_row) = old {
            old_row.status = IdentityStatus::Unbound;
            old_row.unbound_at = Some(now);
            old_row.is_primary = false;
            old_row.active_slot_key = None;
            old_row.updated_at = now;
            old_row.updated_by_id = req.actor.actor_id;
            old_row.updated_by_type = req.actor.actor_type.clone();
            self.store.update_identity(old_row).await?;
        }
        self.bind_identity(BindIdentityRequest {
            user_id: req.user_id,
            identity_type: req.identity_type,
            identifier: req.new_identifier,
            scope_override: req.scope_override,
            verified: true,
            verified_source: req.verified_source,
            set_primary: was_primary,
            actor: req.actor,
        })
        .await
    }
}
