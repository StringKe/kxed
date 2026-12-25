//! 多租户成员管理、最后管理员防锁死（`LastManager`）与一次性邀请令牌签发/接受。

use super::{IssuedTenantInvitation, TenancyService};
use crate::identity::compat::{AuditActorStamp, UtcTimestamp, generate_opaque_token, hash_token};
use crate::identity::error::IdentityError;
use crate::identity::events::IdentityEvent;
use crate::identity::model::{
    IdentityType, MembershipRecord, MembershipStatus, TenantInvitationRecord,
    TenantInvitationStatus, TenantRecord,
};
use crate::identity::normalize::normalize_identifier;
use crate::identity::store::{PageResult, is_tenant_active};
use std::time::Duration;

impl TenancyService {
    /// 向租户加入成员（已是活跃成员返回 `Ok(false)`）。
    pub async fn add_member(
        &self,
        tenant_id: &str,
        user_id: i64,
        role: &str,
        actor: &AuditActorStamp,
    ) -> Result<bool, IdentityError> {
        let tenant = self
            .identity
            .store()
            .find_tenant(tenant_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("tenant not found".to_owned()))?;
        let trimmed_role = role.trim();
        if trimmed_role.is_empty() || trimmed_role.len() > 64 {
            return Err(IdentityError::invalid_input("role", "invalid role name"));
        }
        let now = UtcTimestamp::now();
        let record = MembershipRecord {
            id: kxed_utils::id::next_id_i64(),
            tenant_id: tenant_id.to_owned(),
            user_id,
            role: trimmed_role.to_owned(),
            status: MembershipStatus::Active,
            active_membership_key: Some(MembershipRecord::make_active_key(tenant_id, user_id)),
            created_at: now,
            created_by_id: actor.actor_id,
            created_by_type: actor.actor_type.clone(),
            updated_at: now,
            updated_by_id: actor.actor_id,
            updated_by_type: actor.actor_type.clone(),
            deleted_at: None,
            deleted_by_id: None,
            deleted_by_type: None,
        };
        let added = self.identity.store().add_membership(record).await?;
        if added {
            self.identity
                .events()
                .emit(&IdentityEvent::MembershipChanged {
                    realm_id: tenant.realm_id,
                    tenant_id: tenant_id.to_owned(),
                    user_id,
                    role: trimmed_role.to_owned(),
                    action: "added".to_owned(),
                    occurred_at: now,
                });
        }
        Ok(added)
    }

    /// 修改成员角色（强制 `LastManager` 防锁死：禁止降权租户最后一名有效管理员）。
    pub async fn update_member_role(
        &self,
        tenant_id: &str,
        user_id: i64,
        new_role: &str,
        actor: &AuditActorStamp,
    ) -> Result<(), IdentityError> {
        let tenant = self
            .identity
            .store()
            .find_tenant(tenant_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("tenant not found".to_owned()))?;
        let mut membership = self
            .identity
            .store()
            .find_active_membership(tenant_id, user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("membership not found".to_owned()))?;
        let manager_roles = &self.identity.policy().protected_manager_roles;
        let is_demoting_manager = manager_roles.iter().any(|r| r == &membership.role)
            && !manager_roles.iter().any(|r| r == new_role);
        if is_demoting_manager {
            let count = self
                .identity
                .store()
                .count_active_members_with_roles(tenant_id, manager_roles)
                .await?;
            if count <= 1 {
                return Err(IdentityError::LastManagerProtected);
            }
        }
        let now = UtcTimestamp::now();
        membership.role = new_role.trim().to_owned();
        membership.updated_at = now;
        membership.updated_by_id = actor.actor_id;
        membership.updated_by_type = actor.actor_type.clone();
        self.identity.store().update_membership(membership).await?;
        self.identity
            .events()
            .emit(&IdentityEvent::MembershipChanged {
                realm_id: tenant.realm_id,
                tenant_id: tenant_id.to_owned(),
                user_id,
                role: new_role.trim().to_owned(),
                action: "role_updated".to_owned(),
                occurred_at: now,
            });
        Ok(())
    }

    /// 移出成员（强制 `LastManager` 防锁死；软删并置空 `active_membership_key`）。
    pub async fn remove_member(
        &self,
        tenant_id: &str,
        user_id: i64,
        actor: &AuditActorStamp,
    ) -> Result<(), IdentityError> {
        let tenant = self
            .identity
            .store()
            .find_tenant(tenant_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("tenant not found".to_owned()))?;
        let mut membership = self
            .identity
            .store()
            .find_active_membership(tenant_id, user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("membership not found".to_owned()))?;
        let manager_roles = &self.identity.policy().protected_manager_roles;
        if manager_roles.iter().any(|r| r == &membership.role) {
            let count = self
                .identity
                .store()
                .count_active_members_with_roles(tenant_id, manager_roles)
                .await?;
            if count <= 1 {
                return Err(IdentityError::LastManagerProtected);
            }
        }
        let old_role = membership.role.clone();
        let now = UtcTimestamp::now();
        membership.status = MembershipStatus::Removed;
        membership.active_membership_key = None;
        membership.deleted_at = Some(now);
        membership.deleted_by_id = actor.actor_id;
        membership.deleted_by_type = actor.actor_type.clone();
        membership.updated_at = now;
        self.identity.store().update_membership(membership).await?;
        self.identity
            .events()
            .emit(&IdentityEvent::MembershipChanged {
                realm_id: tenant.realm_id,
                tenant_id: tenant_id.to_owned(),
                user_id,
                role: old_role,
                action: "removed".to_owned(),
                occurred_at: now,
            });
        Ok(())
    }

    /// 签发一次性高熵租户邀请令牌（绑定目标租户、目标标识与目标角色）。
    pub async fn create_invitation(
        &self,
        tenant_id: &str,
        identity_type: IdentityType,
        identifier: &str,
        role: &str,
        ttl: Duration,
        actor: &AuditActorStamp,
    ) -> Result<IssuedTenantInvitation, IdentityError> {
        let tenant = self
            .identity
            .store()
            .find_tenant(tenant_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("tenant not found".to_owned()))?;
        if !is_tenant_active(&tenant) {
            return Err(IdentityError::TenantSuspended);
        }
        let norm = normalize_identifier(&identity_type, identifier)?;
        let (raw_token, token_hash) =
            generate_opaque_token(Some("kxi_")).map_err(IdentityError::unavailable)?;
        let now = UtcTimestamp::now();
        let invitation = TenantInvitationRecord {
            id: kxed_utils::id::next_id_i64(),
            tenant_id: tenant.id,
            realm_id: tenant.realm_id,
            identity_type,
            identifier_key: norm.key,
            role: role.trim().to_owned(),
            token_hash,
            status: TenantInvitationStatus::Pending,
            expires_at: now.checked_add(ttl),
            accepted_by_user_id: None,
            accepted_at: None,
            created_at: now,
            created_by_id: actor.actor_id,
            created_by_type: actor.actor_type.clone(),
            updated_at: now,
            updated_by_id: actor.actor_id,
            updated_by_type: actor.actor_type.clone(),
            deleted_at: None,
            deleted_by_id: None,
            deleted_by_type: None,
        };
        let saved = self
            .identity
            .store()
            .insert_tenant_invitation(invitation)
            .await?;
        Ok(IssuedTenantInvitation {
            raw_token,
            invitation: saved,
        })
    }

    /// 接受一次性租户邀请令牌：校验未过期/未消费并加入租户赋予指定角色。
    pub async fn accept_invitation(
        &self,
        raw_token: &str,
        user_id: i64,
        actor: &AuditActorStamp,
    ) -> Result<TenantInvitationRecord, IdentityError> {
        let token_hash = hash_token(raw_token.trim());
        let Some(mut inv) = self
            .identity
            .store()
            .find_tenant_invitation_by_hash(&token_hash)
            .await?
        else {
            return Err(IdentityError::InvalidChallenge);
        };
        let now = UtcTimestamp::now();
        if inv.status != TenantInvitationStatus::Pending || now >= inv.expires_at {
            return Err(IdentityError::InvalidChallenge);
        }
        let _ = self
            .add_member(&inv.tenant_id, user_id, &inv.role, actor)
            .await?;
        inv.status = TenantInvitationStatus::Accepted;
        inv.accepted_by_user_id = Some(user_id);
        inv.accepted_at = Some(now);
        inv.updated_at = now;
        self.identity.store().update_tenant_invitation(inv).await
    }

    pub async fn list_members_in_tenant(
        &self,
        tenant_id: &str,
        offset: u64,
        limit: u64,
    ) -> Result<PageResult<MembershipRecord>, IdentityError> {
        self.identity
            .store()
            .list_memberships_by_tenant(tenant_id, offset, limit)
            .await
    }

    pub async fn user_tenants(&self, user_id: i64) -> Result<Vec<TenantRecord>, IdentityError> {
        let memberships = self
            .identity
            .store()
            .list_memberships_by_user(user_id)
            .await?;
        let mut out = Vec::with_capacity(memberships.len());
        for m in memberships {
            if let Some(t) = self.identity.store().find_tenant(&m.tenant_id).await? {
                out.push(t);
            }
        }
        Ok(out)
    }

    pub async fn find_role(
        &self,
        tenant_id: &str,
        user_id: i64,
    ) -> Result<Option<String>, IdentityError> {
        Ok(self
            .identity
            .store()
            .find_active_membership(tenant_id, user_id)
            .await?
            .map(|m| m.role))
    }
}
