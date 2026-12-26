//! 多租户生命周期扩展（`TenancyExtension`）：租户创建、停用即时强退与切租户保留 `absolute_expires_at`。

mod members;

use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::events::IdentityEvent;
use crate::identity::model::{TenantInvitationRecord, TenantRecord, TenantStatus};
use crate::identity::service::IdentityHandle;
use crate::identity::store::{PageResult, TenantSortBy, is_tenant_active};
use kxed_core::SecretString;

/// 签发租户邀请返回结果（明文令牌仅此一次返回）。
#[derive(Clone)]
pub struct IssuedTenantInvitation {
    pub raw_token: SecretString,
    pub invitation: TenantInvitationRecord,
}

/// 多租户业务编排服务，与 [`IdentityHandle`] 共享同一套四表与租户扩展表存储。
#[derive(Clone)]
pub struct TenancyService {
    pub(crate) identity: IdentityHandle,
}

impl TenancyService {
    pub fn new(identity: IdentityHandle) -> Self {
        Self { identity }
    }

    pub fn identity(&self) -> &IdentityHandle {
        &self.identity
    }

    /// 创建租户（已存在返回 `Ok(false)`）。
    pub async fn create_tenant(
        &self,
        tenant_id: &str,
        realm_id: &str,
        name: &str,
        actor: &AuditActorStamp,
    ) -> Result<bool, IdentityError> {
        validate_tenant_id(tenant_id)?;
        let trimmed_name = name.trim();
        if trimmed_name.is_empty() || trimmed_name.chars().count() > 191 {
            return Err(IdentityError::invalid_input(
                "name",
                "tenant name must be 1..=191 characters",
            ));
        }
        let now = UtcTimestamp::now();
        let record = TenantRecord {
            id: tenant_id.to_owned(),
            realm_id: realm_id.to_owned(),
            name: trimmed_name.to_owned(),
            status: TenantStatus::Active,
            status_reason: None,
            lock_version: 0,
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
        let created = self.identity.store().create_tenant(record).await?;
        if created {
            crate::auth::invalidate_turn_auth_caches();
        }
        Ok(created)
    }

    /// 开通租户并写入首位管理员成员（租户已存在返回 `Ok(false)`）。
    pub async fn provision_tenant(
        &self,
        tenant_id: &str,
        realm_id: &str,
        name: &str,
        owner_user_id: i64,
        role: &str,
        actor: &AuditActorStamp,
    ) -> Result<bool, IdentityError> {
        if self
            .identity
            .store()
            .find_user_by_id(owner_user_id)
            .await?
            .is_none()
        {
            return Err(IdentityError::NotFound("owner user not found".to_owned()));
        }
        let created = self.create_tenant(tenant_id, realm_id, name, actor).await?;
        if !created {
            return Ok(false);
        }
        let _ = self
            .add_member(tenant_id, owner_user_id, role, actor)
            .await?;
        Ok(true)
    }

    /// 停用或恢复租户：停用后立即吊销该租户下的全部在线会话（不影响用户在其他正常租户下的会话）。
    pub async fn set_tenant_status(
        &self,
        tenant_id: &str,
        status: TenantStatus,
        reason: Option<String>,
        actor: &AuditActorStamp,
    ) -> Result<TenantRecord, IdentityError> {
        let mut tenant = self
            .identity
            .store()
            .find_tenant(tenant_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("tenant not found".to_owned()))?;
        let now = UtcTimestamp::now();
        tenant.status = status;
        tenant.status_reason = reason.clone();
        tenant.updated_at = now;
        tenant.updated_by_id = actor.actor_id;
        tenant.updated_by_type = actor.actor_type.clone();
        let updated = self.identity.store().update_tenant(tenant).await?;
        if status == TenantStatus::Suspended {
            let _ = self
                .identity
                .store()
                .revoke_tenant_sessions(tenant_id, "tenant_suspended", now)
                .await?;
        }
        self.identity
            .events()
            .emit(&IdentityEvent::TenantStatusChanged {
                realm_id: updated.realm_id.clone(),
                tenant_id: updated.id.clone(),
                active: status == TenantStatus::Active,
                reason,
                occurred_at: now,
            });
        Ok(updated)
    }

    /// 切换活跃会话的所属租户：复验成员资格与租户活性，严格保留原 `absolute_expires_at` 硬上限。
    pub async fn switch_tenant(
        &self,
        session_id: i64,
        user_id: i64,
        target_tenant_id: &str,
    ) -> Result<(), IdentityError> {
        let tenant = self
            .identity
            .store()
            .find_tenant(target_tenant_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("tenant not found".to_owned()))?;
        if !is_tenant_active(&tenant) {
            return Err(IdentityError::TenantSuspended);
        }
        let is_member = self
            .identity
            .store()
            .find_active_membership(target_tenant_id, user_id)
            .await?
            .is_some();
        if !is_member {
            return Err(IdentityError::Forbidden(
                "user is not a member of target tenant".to_owned(),
            ));
        }
        let switched = self
            .identity
            .store()
            .switch_session_tenant(session_id, target_tenant_id)
            .await?;
        if !switched {
            return Err(IdentityError::Unauthenticated(
                "session not found or revoked".to_owned(),
            ));
        }
        crate::auth::invalidate_turn_auth_caches();
        Ok(())
    }

    pub async fn find_tenant(
        &self,
        tenant_id: &str,
    ) -> Result<Option<TenantRecord>, IdentityError> {
        crate::identity::turn_cache::load_tenant(self.identity.store(), tenant_id).await
    }

    pub async fn list_tenants(
        &self,
        realm_id: Option<&str>,
        sort: TenantSortBy,
        offset: u64,
        limit: u64,
    ) -> Result<PageResult<TenantRecord>, IdentityError> {
        self.identity
            .store()
            .list_tenants(realm_id, sort, offset, limit)
            .await
    }
}

fn validate_tenant_id(id: &str) -> Result<(), IdentityError> {
    if id.is_empty()
        || id.len() > 191
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return Err(IdentityError::invalid_input(
            "tenant_id",
            "tenant_id must be 1..=191 ASCII identifier characters",
        ));
    }
    Ok(())
}
