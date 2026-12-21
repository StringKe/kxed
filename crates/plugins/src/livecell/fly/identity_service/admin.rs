//! [`FlyIdentityService`] 的 [`AccountAdmin`] 管理面实现：强制改密、成员同步钩子与全量成员列举。

use super::{map_identity_err, FlyIdentityService};
use crate::identity::{
    AuditActorStamp, IdentityType, RegisterRequest, RiskCtx, TenantSortBy, UserKind,
};
use kxed_core::SecretString;
use kxed_livecell::fly::account::{
    is_valid_account_name, AccountAdmin, AccountError, AccountRecord, AccountTenant,
    MemberListSort, MemberRecord, MembershipChange, NewAccount, TenantListSort, TotpRekey,
    UserListSort,
};

impl FlyIdentityService {
    /// 读取全部活跃成员 `(user_id, tenant_id, role)`，供启动期同步至 Cedar `EntityStore`。
    pub async fn list_all_memberships(&self) -> Result<Vec<(i64, String, String)>, AccountError> {
        let Some(ref tenancy) = self.tenancy else {
            return Ok(Vec::new());
        };
        let tenants = tenancy
            .list_tenants(Some(&self.realm_id), TenantSortBy::IdAsc, 0, u64::MAX)
            .await
            .map_err(map_identity_err)?;
        let mut rows = Vec::new();
        for tenant in tenants.items {
            let members = tenancy
                .list_members_in_tenant(&tenant.id, 0, u64::MAX)
                .await
                .map_err(map_identity_err)?;
            for member in members.items {
                rows.push((member.user_id, member.tenant_id, member.role));
            }
        }
        Ok(rows)
    }
}

impl AccountAdmin for FlyIdentityService {
    async fn create_tenant(&self, id: &str, name: &str) -> Result<bool, AccountError> {
        self.adapter.create_tenant(id, name).await
    }

    async fn provision_tenant(
        &self,
        id: &str,
        name: &str,
        user: i64,
        role: &str,
    ) -> Result<bool, AccountError> {
        let created = self.adapter.provision_tenant(id, name, user, role).await?;
        if created {
            self.notify_membership(MembershipChange::Added {
                user_id: user,
                tenant_id: id.to_owned(),
                role: role.to_owned(),
            })
            .await;
        }
        Ok(created)
    }

    async fn find_tenant(&self, id: &str) -> Result<Option<AccountTenant>, AccountError> {
        self.adapter.find_tenant(id).await
    }

    async fn list_tenants(
        &self,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        self.adapter.list_tenants(after, limit).await
    }

    async fn list_tenants_page(
        &self,
        sort: TenantListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<AccountTenant>, u64), AccountError> {
        self.adapter.list_tenants_page(sort, offset, limit).await
    }

    fn min_password_chars(&self) -> usize {
        self.adapter.min_password_chars()
    }

    async fn create_user(&self, account: NewAccount<'_>) -> Result<i64, AccountError> {
        if !is_valid_account_name(account.username) || !is_valid_account_name(account.display_name)
        {
            return Err(AccountError::InvalidName);
        }
        let username = crate::identity::normalize::normalize_identifier(
            &IdentityType::Username,
            account.username,
        )
        .map_err(map_identity_err)?;
        let req = RegisterRequest {
            realm_id: self.realm_id.clone(),
            kind: UserKind::Staff,
            identity_type: IdentityType::Username,
            identifier: username.key,
            scope_override: None,
            password: Some(SecretString::from(account.password.to_owned())),
            display_name: Some(account.display_name.to_owned()),
            preferred_locale: None,
            timezone: None,
            verified: true,
            verified_source: Some("fly_admin".to_owned()),
            is_must_rotate_password: self.force_password_change_on_reset,
            risk: RiskCtx::default(),
            actor: AuditActorStamp::system(),
        };
        let (user, _) = self
            .handle
            .register_by_admin(req)
            .await
            .map_err(map_identity_err)?;
        Ok(user.id)
    }

    async fn find_user_id(&self, username: &str) -> Result<Option<i64>, AccountError> {
        self.adapter.find_user_id(username).await
    }

    async fn find_by_username(
        &self,
        username: &str,
    ) -> Result<Option<AccountRecord>, AccountError> {
        self.adapter.find_by_username(username).await
    }

    async fn find_by_id(&self, user: i64) -> Result<Option<AccountRecord>, AccountError> {
        self.adapter.find_by_id(user).await
    }

    async fn find_security_stamp(&self, user: i64) -> Result<Option<String>, AccountError> {
        self.adapter.find_security_stamp(user).await
    }

    async fn list_users(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        self.adapter.list_users(after, limit).await
    }

    async fn list_users_by_prefix(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        self.adapter
            .list_users_by_prefix(prefix, after, limit)
            .await
    }

    async fn list_users_page(
        &self,
        prefix: Option<&str>,
        sort: UserListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<AccountRecord>, u64), AccountError> {
        self.adapter
            .list_users_page(prefix, sort, offset, limit)
            .await
    }

    async fn list_members_in_tenant(
        &self,
        tenant: &str,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        self.adapter
            .list_members_in_tenant(tenant, after, limit)
            .await
    }

    async fn list_members_in_tenant_page(
        &self,
        tenant: &str,
        sort: MemberListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<MemberRecord>, u64), AccountError> {
        self.adapter
            .list_members_in_tenant_page(tenant, sort, offset, limit)
            .await
    }

    async fn set_disabled(&self, user: i64, disabled: bool) -> Result<(), AccountError> {
        self.adapter.set_disabled(user, disabled).await
    }

    async fn set_password(&self, user: i64, password: &str) -> Result<(), AccountError> {
        let secret = SecretString::from(password.to_owned());
        self.handle
            .change_password(
                user,
                None,
                &secret,
                None,
                self.force_password_change_on_reset,
                &AuditActorStamp::system(),
            )
            .await
            .map(|_| ())
            .map_err(map_identity_err)
    }

    async fn delete_user(&self, user: i64) -> Result<(), AccountError> {
        let removed_memberships = self.user_memberships(user).await?;
        #[cfg(feature = "livecell-fly-seaorm")]
        if self.sql.is_some() {
            self.delete_user_sql(user).await?;
            for (tenant_id, previous_role) in removed_memberships {
                self.notify_membership(MembershipChange::Removed {
                    user_id: user,
                    tenant_id,
                    previous_role,
                    previous_role_still_held: false,
                })
                .await;
            }
            return Ok(());
        }
        self.adapter.delete_user(user).await?;
        for (tenant_id, previous_role) in removed_memberships {
            self.notify_membership(MembershipChange::Removed {
                user_id: user,
                tenant_id,
                previous_role,
                previous_role_still_held: false,
            })
            .await;
        }
        Ok(())
    }

    async fn add_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<bool, AccountError> {
        let added = self
            .adapter
            .add_member_in_tenant(user, tenant, role)
            .await?;
        if added {
            self.notify_membership(MembershipChange::Added {
                user_id: user,
                tenant_id: tenant.to_owned(),
                role: role.to_owned(),
            })
            .await;
        }
        Ok(added)
    }

    async fn update_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<(), AccountError> {
        let previous_role = self.adapter.find_role_in_tenant(user, tenant).await?;
        self.adapter
            .update_member_in_tenant(user, tenant, role)
            .await?;
        if let Some(previous_role) = previous_role {
            let previous_role_still_held = if previous_role == role {
                true
            } else {
                self.has_role_in_any_tenant(user, &previous_role).await?
            };
            self.notify_membership(MembershipChange::Updated {
                user_id: user,
                tenant_id: tenant.to_owned(),
                previous_role,
                role: role.to_owned(),
                previous_role_still_held,
            })
            .await;
        }
        Ok(())
    }

    async fn remove_member_in_tenant(&self, user: i64, tenant: &str) -> Result<(), AccountError> {
        let previous_role = self.adapter.find_role_in_tenant(user, tenant).await?;
        self.adapter.remove_member_in_tenant(user, tenant).await?;
        if let Some(previous_role) = previous_role {
            let previous_role_still_held =
                self.has_role_in_any_tenant(user, &previous_role).await?;
            self.notify_membership(MembershipChange::Removed {
                user_id: user,
                tenant_id: tenant.to_owned(),
                previous_role,
                previous_role_still_held,
            })
            .await;
        }
        Ok(())
    }

    async fn find_role_in_tenant(
        &self,
        user: i64,
        tenant: &str,
    ) -> Result<Option<String>, AccountError> {
        self.adapter.find_role_in_tenant(user, tenant).await
    }

    async fn import_totp(&self, user: i64, secret: &[u8]) -> Result<(), AccountError> {
        self.adapter.import_totp(user, secret).await
    }

    async fn reset_totp(&self, user: i64) -> Result<(), AccountError> {
        self.adapter.reset_totp(user).await
    }

    async fn rekey_totp(&self) -> Result<TotpRekey, AccountError> {
        self.adapter.rekey_totp().await
    }
}
