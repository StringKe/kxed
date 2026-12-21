//! Fly 后台 [`AccountAdmin`] 的租户与成员管理辅助实现。

use super::fly::FlyIdentityAdapter;
use super::fly_tokens::{extract_profile_fields, map_identity_to_account_err};
use crate::identity::compat::AuditActorStamp;
use crate::identity::error::IdentityError;
use crate::identity::model::{IdentityType, User};
use crate::identity::store::TenantSortBy;
use crate::identity::tenancy::TenancyService;
use kxed_livecell::fly::account::{
    is_valid_account_name, is_valid_tenant_id, AccountAdmin, AccountError, AccountRecord,
    AccountTenant, MemberListSort, MemberRecord, MemberSortColumn, TenantListSort,
    TenantSortColumn,
};
use kxed_livecell::sdui::SortDirection;

impl FlyIdentityAdapter {
    pub(super) async fn to_account_record(
        &self,
        user: &User,
    ) -> Result<AccountRecord, AccountError> {
        let summary = self
            .handle
            .account_summary(user.id)
            .await
            .map_err(map_identity_to_account_err)?;
        let (identifier, display_name, identifiers) =
            extract_profile_fields(&summary.user, &summary.identities);
        Ok(AccountRecord {
            id: summary.user.id,
            identifier,
            identifiers,
            display_name,
            disabled: !summary.user.is_operable(),
            totp_enabled: summary.totp_enabled,
        })
    }

    pub(super) fn username_scope(&self) -> String {
        self.handle
            .policy()
            .rule_for_realm(&self.realm_id, &IdentityType::Username)
            .map(|r| r.scope.resolve(&self.realm_id, None))
            .unwrap_or_else(|| "global".to_owned())
    }

    fn require_tenancy(&self) -> Result<&TenancyService, AccountError> {
        self.tenancy.as_ref().ok_or(AccountError::Unavailable)
    }

    pub(super) async fn admin_create_tenant(
        &self,
        id: &str,
        name: &str,
    ) -> Result<bool, AccountError> {
        if !is_valid_tenant_id(id) || !is_valid_account_name(name) {
            return Err(AccountError::InvalidName);
        }
        self.require_tenancy()?
            .create_tenant(id, &self.realm_id, name, &AuditActorStamp::system())
            .await
            .map_err(map_identity_to_account_err)
    }

    pub(super) async fn admin_provision_tenant(
        &self,
        id: &str,
        name: &str,
        user: i64,
        role: &str,
    ) -> Result<bool, AccountError> {
        if !is_valid_tenant_id(id) || !is_valid_account_name(name) || !is_valid_account_name(role) {
            return Err(AccountError::InvalidName);
        }
        self.require_tenancy()?
            .provision_tenant(
                id,
                &self.realm_id,
                name,
                user,
                role,
                &AuditActorStamp::system(),
            )
            .await
            .map_err(map_identity_to_account_err)
    }

    pub(super) async fn admin_find_tenant(
        &self,
        id: &str,
    ) -> Result<Option<AccountTenant>, AccountError> {
        let found = self
            .require_tenancy()?
            .find_tenant(id)
            .await
            .map_err(map_identity_to_account_err)?;
        Ok(found.map(|t| AccountTenant {
            id: t.id,
            name: t.name,
        }))
    }

    pub(super) async fn admin_list_tenants(
        &self,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        let page = self
            .require_tenancy()?
            .list_tenants(Some(&self.realm_id), TenantSortBy::IdAsc, 0, u64::MAX)
            .await
            .map_err(map_identity_to_account_err)?;
        Ok(page
            .items
            .into_iter()
            .filter(|t| after.is_none_or(|cursor| t.id.as_str() > cursor))
            .take(limit as usize)
            .map(|t| AccountTenant {
                id: t.id,
                name: t.name,
            })
            .collect())
    }

    pub(super) async fn admin_list_tenants_page(
        &self,
        sort: TenantListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<AccountTenant>, u64), AccountError> {
        let store_sort = match (sort.column, sort.direction) {
            (TenantSortColumn::Id, SortDirection::Asc) => TenantSortBy::IdAsc,
            (TenantSortColumn::Id, SortDirection::Desc) => TenantSortBy::IdDesc,
            (TenantSortColumn::Name, SortDirection::Asc) => TenantSortBy::NameAsc,
            (TenantSortColumn::Name, SortDirection::Desc) => TenantSortBy::NameDesc,
        };
        let page = self
            .require_tenancy()?
            .list_tenants(Some(&self.realm_id), store_sort, offset, limit)
            .await
            .map_err(map_identity_to_account_err)?;
        let items = page
            .items
            .into_iter()
            .map(|t| AccountTenant {
                id: t.id,
                name: t.name,
            })
            .collect();
        Ok((items, page.total))
    }

    pub(super) async fn admin_list_members_in_tenant(
        &self,
        tenant: &str,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        let page = self
            .require_tenancy()?
            .list_members_in_tenant(tenant, 0, u64::MAX)
            .await
            .map_err(map_identity_to_account_err)?;
        let mut out = Vec::new();
        for m in page
            .items
            .into_iter()
            .filter(|m| after.is_none_or(|cursor| m.user_id > cursor))
            .take(limit as usize)
        {
            if let Some(account) = self.find_by_id(m.user_id).await? {
                out.push(MemberRecord {
                    account,
                    role: m.role,
                });
            }
        }
        Ok(out)
    }

    pub(super) async fn admin_list_members_in_tenant_page(
        &self,
        tenant: &str,
        sort: MemberListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<MemberRecord>, u64), AccountError> {
        let page = self
            .require_tenancy()?
            .list_members_in_tenant(tenant, 0, u64::MAX)
            .await
            .map_err(map_identity_to_account_err)?;
        let mut rows = Vec::with_capacity(page.items.len());
        for m in page.items {
            if let Some(account) = self.find_by_id(m.user_id).await? {
                rows.push(MemberRecord {
                    account,
                    role: m.role,
                });
            }
        }
        rows.sort_by(|a, b| {
            let ord = match sort.column {
                MemberSortColumn::Id => a.account.id.cmp(&b.account.id),
                MemberSortColumn::Username => a.account.identifier.cmp(&b.account.identifier),
                MemberSortColumn::Role => a.role.cmp(&b.role),
            };
            if sort.direction == SortDirection::Desc {
                ord.reverse()
            } else {
                ord
            }
        });
        let total = rows.len() as u64;
        let sliced = rows
            .into_iter()
            .skip(offset as usize)
            .take(limit as usize)
            .collect();
        Ok((sliced, total))
    }

    pub(super) async fn admin_add_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<bool, AccountError> {
        if !is_valid_tenant_id(tenant) || !is_valid_account_name(role) {
            return Err(AccountError::InvalidName);
        }
        self.require_tenancy()?
            .add_member(tenant, user, role, &AuditActorStamp::system())
            .await
            .map_err(map_identity_to_account_err)
    }

    pub(super) async fn admin_update_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<(), AccountError> {
        if !is_valid_account_name(role) {
            return Err(AccountError::InvalidName);
        }
        self.require_tenancy()?
            .update_member_role(tenant, user, role, &AuditActorStamp::system())
            .await
            .map_err(|err| match err {
                IdentityError::NotFound(_) => AccountError::NotMember,
                other => map_identity_to_account_err(other),
            })
    }

    pub(super) async fn admin_remove_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
    ) -> Result<(), AccountError> {
        self.require_tenancy()?
            .remove_member(tenant, user, &AuditActorStamp::system())
            .await
            .map_err(|err| match err {
                IdentityError::NotFound(_) => AccountError::NotMember,
                other => map_identity_to_account_err(other),
            })
    }

    pub(super) async fn admin_find_role_in_tenant(
        &self,
        user: i64,
        tenant: &str,
    ) -> Result<Option<String>, AccountError> {
        self.require_tenancy()?
            .find_role(tenant, user)
            .await
            .map_err(map_identity_to_account_err)
    }
}
