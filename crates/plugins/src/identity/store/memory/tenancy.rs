//! `MemoryIdentityStore` 多租户（`TenancyStore`）实现。

use super::MemoryIdentityStore;
use crate::identity::error::IdentityError;
use crate::identity::model::{
    MembershipRecord, MembershipStatus, TenantInvitationRecord, TenantRecord,
};
use crate::identity::store::{PageResult, TenancyStore, TenantSortBy};
use kxed_core::auth::BoxFuture;

impl TenancyStore for MemoryIdentityStore {
    fn create_tenant<'a>(
        &'a self,
        tenant: TenantRecord,
    ) -> BoxFuture<'a, Result<bool, IdentityError>> {
        Box::pin(async move {
            let mut guard = self.write_state()?;
            if guard.tenants.contains_key(&tenant.id) {
                return Ok(false);
            }
            guard.tenants.insert(tenant.id.clone(), tenant);
            Ok(true)
        })
    }

    fn find_tenant<'a>(
        &'a self,
        tenant_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<TenantRecord>, IdentityError>> {
        Box::pin(async move {
            let guard = self.read_state()?;
            Ok(guard
                .tenants
                .get(tenant_id)
                .filter(|t| t.deleted_at.is_none())
                .cloned())
        })
    }

    fn update_tenant<'a>(
        &'a self,
        mut tenant: TenantRecord,
    ) -> BoxFuture<'a, Result<TenantRecord, IdentityError>> {
        Box::pin(async move {
            let mut guard = self.write_state()?;
            let Some(existing) = guard.tenants.get(&tenant.id) else {
                return Err(IdentityError::NotFound("tenant not found".to_owned()));
            };
            if existing.lock_version != tenant.lock_version {
                return Err(IdentityError::Conflict(
                    "tenant lock_version mismatch".to_owned(),
                ));
            }
            tenant.lock_version += 1;
            guard.tenants.insert(tenant.id.clone(), tenant.clone());
            Ok(tenant)
        })
    }

    fn list_tenants<'a>(
        &'a self,
        realm_id: Option<&'a str>,
        sort: TenantSortBy,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'a, Result<PageResult<TenantRecord>, IdentityError>> {
        Box::pin(async move {
            let guard = self.read_state()?;
            let mut items: Vec<_> = guard
                .tenants
                .values()
                .filter(|t| t.deleted_at.is_none() && realm_id.is_none_or(|r| t.realm_id == r))
                .cloned()
                .collect();
            match sort {
                TenantSortBy::IdAsc => items.sort_by(|a, b| a.id.cmp(&b.id)),
                TenantSortBy::IdDesc => items.sort_by(|a, b| b.id.cmp(&a.id)),
                TenantSortBy::NameAsc => {
                    items.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)))
                }
                TenantSortBy::NameDesc => {
                    items.sort_by(|a, b| b.name.cmp(&a.name).then(b.id.cmp(&a.id)))
                }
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
        })
    }

    fn add_membership<'a>(
        &'a self,
        membership: MembershipRecord,
    ) -> BoxFuture<'a, Result<bool, IdentityError>> {
        Box::pin(async move {
            let mut guard = self.write_state()?;
            if let Some(ref key) = membership.active_membership_key {
                if guard
                    .memberships
                    .values()
                    .any(|m| m.active_membership_key.as_deref() == Some(key.as_str()))
                {
                    return Ok(false);
                }
            }
            guard.memberships.insert(membership.id, membership);
            Ok(true)
        })
    }

    fn update_membership<'a>(
        &'a self,
        membership: MembershipRecord,
    ) -> BoxFuture<'a, Result<MembershipRecord, IdentityError>> {
        Box::pin(async move {
            let mut guard = self.write_state()?;
            if !guard.memberships.contains_key(&membership.id) {
                return Err(IdentityError::NotFound("membership not found".to_owned()));
            }
            if let Some(ref key) = membership.active_membership_key {
                if guard.memberships.values().any(|m| {
                    m.id != membership.id && m.active_membership_key.as_deref() == Some(key)
                }) {
                    return Err(IdentityError::Conflict(
                        "uk_memberships_active violated".to_owned(),
                    ));
                }
            }
            guard.memberships.insert(membership.id, membership.clone());
            Ok(membership)
        })
    }

    fn find_active_membership<'a>(
        &'a self,
        tenant_id: &'a str,
        user_id: i64,
    ) -> BoxFuture<'a, Result<Option<MembershipRecord>, IdentityError>> {
        Box::pin(async move {
            let guard = self.read_state()?;
            Ok(guard
                .memberships
                .values()
                .find(|m| {
                    m.tenant_id == tenant_id
                        && m.user_id == user_id
                        && m.status == MembershipStatus::Active
                        && m.deleted_at.is_none()
                })
                .cloned())
        })
    }

    fn list_memberships_by_user(
        &self,
        user_id: i64,
    ) -> BoxFuture<'_, Result<Vec<MembershipRecord>, IdentityError>> {
        Box::pin(async move {
            let guard = self.read_state()?;
            let mut list: Vec<_> = guard
                .memberships
                .values()
                .filter(|m| {
                    m.user_id == user_id
                        && m.status == MembershipStatus::Active
                        && m.deleted_at.is_none()
                })
                .cloned()
                .collect();
            list.sort_by(|a, b| a.tenant_id.cmp(&b.tenant_id));
            Ok(list)
        })
    }

    fn list_memberships_by_tenant<'a>(
        &'a self,
        tenant_id: &'a str,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'a, Result<PageResult<MembershipRecord>, IdentityError>> {
        Box::pin(async move {
            let guard = self.read_state()?;
            let mut list: Vec<_> = guard
                .memberships
                .values()
                .filter(|m| {
                    m.tenant_id == tenant_id
                        && m.status == MembershipStatus::Active
                        && m.deleted_at.is_none()
                })
                .cloned()
                .collect();
            list.sort_by_key(|m| m.user_id);
            let total = list.len() as u64;
            let paged = list
                .into_iter()
                .skip(offset as usize)
                .take(limit as usize)
                .collect();
            Ok(PageResult {
                items: paged,
                total,
            })
        })
    }

    fn count_active_members_with_roles<'a>(
        &'a self,
        tenant_id: &'a str,
        roles: &'a [String],
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        Box::pin(async move {
            let guard = self.read_state()?;
            let count = guard
                .memberships
                .values()
                .filter(|m| {
                    m.tenant_id == tenant_id
                        && m.status == MembershipStatus::Active
                        && m.deleted_at.is_none()
                        && roles.iter().any(|r| r == &m.role)
                })
                .count();
            Ok(count as u64)
        })
    }

    fn insert_tenant_invitation<'a>(
        &'a self,
        invitation: TenantInvitationRecord,
    ) -> BoxFuture<'a, Result<TenantInvitationRecord, IdentityError>> {
        Box::pin(async move {
            let mut guard = self.write_state()?;
            if guard
                .invitations
                .values()
                .any(|i| i.token_hash == invitation.token_hash)
            {
                return Err(IdentityError::Conflict(
                    "uk_tinv_token_hash violated".to_owned(),
                ));
            }
            guard.invitations.insert(invitation.id, invitation.clone());
            Ok(invitation)
        })
    }

    fn find_tenant_invitation_by_hash<'a>(
        &'a self,
        token_hash: &'a str,
    ) -> BoxFuture<'a, Result<Option<TenantInvitationRecord>, IdentityError>> {
        Box::pin(async move {
            let guard = self.read_state()?;
            Ok(guard
                .invitations
                .values()
                .find(|i| i.token_hash == token_hash && i.deleted_at.is_none())
                .cloned())
        })
    }

    fn update_tenant_invitation<'a>(
        &'a self,
        invitation: TenantInvitationRecord,
    ) -> BoxFuture<'a, Result<TenantInvitationRecord, IdentityError>> {
        Box::pin(async move {
            let mut guard = self.write_state()?;
            if !guard.invitations.contains_key(&invitation.id) {
                return Err(IdentityError::NotFound("invitation not found".to_owned()));
            }
            guard.invitations.insert(invitation.id, invitation.clone());
            Ok(invitation)
        })
    }
}
