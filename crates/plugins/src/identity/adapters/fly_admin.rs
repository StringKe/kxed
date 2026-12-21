//! Fly 后台 [`AccountAdmin`] 管理面实现（用户 CRUD、防锁死保护、TOTP 管理与 `rekey_totp`）。

use super::fly::FlyIdentityAdapter;
use super::fly_tokens::{map_identity_to_account_err, normalize_username_for_lookup};
use crate::identity::compat::AuditActorStamp;
use crate::identity::config::DeleteMode;
use crate::identity::hooks::RiskCtx;
use crate::identity::model::{IdentityStatus, IdentityType, UserKind, UserStatus};
use crate::identity::store::UserSortBy;
use crate::identity::types::{DeleteAccountRequest, RegisterRequest};
use kxed_core::SecretString;
use kxed_livecell::fly::account::{
    is_valid_account_name, AccountAdmin, AccountError, AccountRecord, AccountTenant,
    MemberListSort, MemberRecord, NewAccount, TenantListSort, TotpRekey, UserListSort,
    UserSortColumn,
};
use kxed_livecell::sdui::SortDirection;

impl AccountAdmin for FlyIdentityAdapter {
    async fn create_tenant(&self, id: &str, name: &str) -> Result<bool, AccountError> {
        self.admin_create_tenant(id, name).await
    }

    async fn provision_tenant(
        &self,
        id: &str,
        name: &str,
        user: i64,
        role: &str,
    ) -> Result<bool, AccountError> {
        self.admin_provision_tenant(id, name, user, role).await
    }

    async fn find_tenant(&self, id: &str) -> Result<Option<AccountTenant>, AccountError> {
        self.admin_find_tenant(id).await
    }

    async fn list_tenants(
        &self,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        self.admin_list_tenants(after, limit).await
    }

    async fn list_tenants_page(
        &self,
        sort: TenantListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<AccountTenant>, u64), AccountError> {
        self.admin_list_tenants_page(sort, offset, limit).await
    }

    fn min_password_chars(&self) -> usize {
        self.handle.policy().credentials.password.min_length
    }

    async fn create_user(&self, account: NewAccount<'_>) -> Result<i64, AccountError> {
        if !is_valid_account_name(account.username) || !is_valid_account_name(account.display_name)
        {
            return Err(AccountError::InvalidName);
        }
        let req = RegisterRequest {
            realm_id: self.realm_id.clone(),
            kind: UserKind::Staff,
            identity_type: IdentityType::Username,
            identifier: account.username.to_owned(),
            scope_override: None,
            password: Some(SecretString::from(account.password.to_owned())),
            display_name: Some(account.display_name.to_owned()),
            preferred_locale: None,
            timezone: None,
            verified: true,
            verified_source: Some("fly_admin".to_owned()),
            is_must_rotate_password: false,
            risk: RiskCtx::default(),
            actor: AuditActorStamp::system(),
        };
        let (user, _) = self
            .handle
            .register_by_admin(req)
            .await
            .map_err(map_identity_to_account_err)?;
        Ok(user.id)
    }

    async fn find_user_id(&self, username: &str) -> Result<Option<i64>, AccountError> {
        let key = normalize_username_for_lookup(username)?;
        let scope = self.username_scope();
        let found = self
            .handle
            .store()
            .find_identity_by_key(&scope, &IdentityType::Username, &key)
            .await
            .map_err(map_identity_to_account_err)?;
        Ok(found
            .filter(|row| row.status == IdentityStatus::Active)
            .map(|row| row.user_id))
    }

    async fn find_by_username(
        &self,
        username: &str,
    ) -> Result<Option<AccountRecord>, AccountError> {
        let Some(uid) = self.find_user_id(username).await? else {
            return Ok(None);
        };
        self.find_by_id(uid).await
    }

    async fn find_by_id(&self, user: i64) -> Result<Option<AccountRecord>, AccountError> {
        let Some(u) = self
            .handle
            .store()
            .find_user_by_id(user)
            .await
            .map_err(map_identity_to_account_err)?
        else {
            return Ok(None);
        };
        if u.realm_id != self.realm_id || u.deleted_at.is_some() {
            return Ok(None);
        }
        Ok(Some(self.to_account_record(&u).await?))
    }

    async fn find_security_stamp(&self, user: i64) -> Result<Option<String>, AccountError> {
        let found = self
            .handle
            .store()
            .find_user_by_id(user)
            .await
            .map_err(map_identity_to_account_err)?;
        Ok(found
            .filter(|u| u.is_operable() && u.realm_id == self.realm_id)
            .map(|u| u.security_stamp))
    }

    async fn list_users(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        let page = self
            .handle
            .list_users(Some(&self.realm_id), None, UserSortBy::IdAsc, 0, u64::MAX)
            .await
            .map_err(map_identity_to_account_err)?;
        let mut out = Vec::new();
        for user in page
            .items
            .into_iter()
            .filter(|u| after.is_none_or(|cursor| u.id > cursor))
            .take(limit as usize)
        {
            out.push(self.to_account_record(&user).await?);
        }
        Ok(out)
    }

    async fn list_users_by_prefix(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        let page = self
            .handle
            .list_users(
                Some(&self.realm_id),
                Some(prefix),
                UserSortBy::IdentifierAsc,
                0,
                u64::MAX,
            )
            .await
            .map_err(map_identity_to_account_err)?;
        let mut out = Vec::new();
        for user in page.items {
            let rec = self.to_account_record(&user).await?;
            if after.is_none_or(|cursor| rec.identifier.as_str() > cursor) {
                out.push(rec);
                if out.len() >= limit as usize {
                    break;
                }
            }
        }
        Ok(out)
    }

    async fn list_users_page(
        &self,
        prefix: Option<&str>,
        sort: UserListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<AccountRecord>, u64), AccountError> {
        let store_sort = match (sort.column, sort.direction) {
            (UserSortColumn::Id, SortDirection::Asc) => UserSortBy::IdAsc,
            (UserSortColumn::Id, SortDirection::Desc) => UserSortBy::IdDesc,
            (UserSortColumn::Username, _) => UserSortBy::IdentifierAsc,
        };
        let page = self
            .handle
            .list_users(Some(&self.realm_id), prefix, store_sort, offset, limit)
            .await
            .map_err(map_identity_to_account_err)?;
        let mut out = Vec::with_capacity(page.items.len());
        for user in &page.items {
            out.push(self.to_account_record(user).await?);
        }
        if sort.column == UserSortColumn::Username && sort.direction == SortDirection::Desc {
            out.reverse();
        }
        Ok((out, page.total))
    }

    async fn list_members_in_tenant(
        &self,
        tenant: &str,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        self.admin_list_members_in_tenant(tenant, after, limit)
            .await
    }

    async fn list_members_in_tenant_page(
        &self,
        tenant: &str,
        sort: MemberListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<MemberRecord>, u64), AccountError> {
        self.admin_list_members_in_tenant_page(tenant, sort, offset, limit)
            .await
    }

    async fn set_disabled(&self, user: i64, disabled: bool) -> Result<(), AccountError> {
        if disabled && self.protected_users.read().contains(&user) {
            return Err(AccountError::ProtectedAccount);
        }
        let target = if disabled {
            UserStatus::Suspended
        } else {
            UserStatus::Active
        };
        self.handle
            .set_user_status(user, target, None, &AuditActorStamp::system())
            .await
            .map(|_| ())
            .map_err(map_identity_to_account_err)
    }

    async fn set_password(&self, user: i64, password: &str) -> Result<(), AccountError> {
        let secret = SecretString::from(password.to_owned());
        self.handle
            .change_password(user, None, &secret, None, false, &AuditActorStamp::system())
            .await
            .map(|_| ())
            .map_err(map_identity_to_account_err)
    }

    async fn delete_user(&self, user: i64) -> Result<(), AccountError> {
        if self.protected_users.read().contains(&user) {
            return Err(AccountError::ProtectedAccount);
        }
        self.handle
            .delete_or_erase_account(DeleteAccountRequest {
                user_id: user,
                mode: Some(DeleteMode::SoftDelete),
                reason: "admin_delete".to_owned(),
                actor: AuditActorStamp::system(),
            })
            .await
            .map(|_| ())
            .map_err(map_identity_to_account_err)
    }

    async fn add_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<bool, AccountError> {
        self.admin_add_member_in_tenant(user, tenant, role).await
    }

    async fn update_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<(), AccountError> {
        self.admin_update_member_in_tenant(user, tenant, role).await
    }

    async fn remove_member_in_tenant(&self, user: i64, tenant: &str) -> Result<(), AccountError> {
        self.admin_remove_member_in_tenant(user, tenant).await
    }

    async fn find_role_in_tenant(
        &self,
        user: i64,
        tenant: &str,
    ) -> Result<Option<String>, AccountError> {
        self.admin_find_role_in_tenant(user, tenant).await
    }

    async fn import_totp(&self, user: i64, secret: &[u8]) -> Result<(), AccountError> {
        self.handle
            .import_totp_secret(user, secret, &AuditActorStamp::system())
            .await
            .map_err(map_identity_to_account_err)
    }

    async fn reset_totp(&self, user: i64) -> Result<(), AccountError> {
        self.handle
            .reset_totp(user, None, &AuditActorStamp::system())
            .await
            .map_err(map_identity_to_account_err)
    }

    async fn rekey_totp(&self) -> Result<TotpRekey, AccountError> {
        let report = self
            .handle
            .rekey_encrypted_secrets(200, &AuditActorStamp::system())
            .await
            .map_err(map_identity_to_account_err)?;
        Ok(TotpRekey {
            rekeyed: report.rekeyed,
            unreadable: report.unreadable,
        })
    }
}
