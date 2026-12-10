//! Fly 内置成员页、用户管理页与租户管理页的接线：统一消费 `core::auth::Authorizer`（无 `TenantRoles` / `Operators` 泛型）。

use super::FlyAccounts;
use crate::auth::RevokeScope;
use kxed_livecell::fly::account::{AccountError, MembersResource, TenantsResource, UsersResource};
use std::fmt;

/// [`FlyAccounts::members_resource`] / [`FlyAccounts::users_resource`] / [`FlyAccounts::tenants_resource`] 构造失败原因。
#[derive(Debug)]
#[non_exhaustive]
pub enum FlyAccountResourceError {
    Account(AccountError),
}

impl fmt::Display for FlyAccountResourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Account(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for FlyAccountResourceError {}

impl From<AccountError> for FlyAccountResourceError {
    fn from(error: AccountError) -> Self {
        Self::Account(error)
    }
}

impl FlyAccounts {
    /// 本租户成员管理页（默认按 `Account::Action::ManageMembers` 交由 `core::auth::Authorizer` 判定）。
    pub fn members_resource(&self) -> Result<MembersResource, FlyAccountResourceError> {
        Ok(
            MembersResource::new(self.service()?.clone(), self.account_guard()?)
                .with_lifecycle(self.lifecycle_sink()),
        )
    }

    /// 全站用户管理页（默认按 `Account::Action::ManageUsers` 交由 `core::auth::Authorizer` 判定）。
    pub fn users_resource(&self) -> Result<UsersResource, FlyAccountResourceError> {
        let service = self.service()?.clone();
        let guard = self.account_guard()?;
        let accounts = self.clone();
        let revoke = move |user: i64| {
            let accounts = accounts.clone();
            async move {
                let subject = user.to_string();
                let revoked = match accounts.installed() {
                    Ok(installed) => installed
                        .auth
                        .revoke(&subject, RevokeScope::All)
                        .await
                        .map_err(|error| error.to_string()),
                    Err(error) => Err(error.to_string()),
                };
                if let Err(error) = revoked {
                    tracing::warn!(target: "kxed::livecell", %error, "the Fly account was deleted from the users page but revoking its sessions failed; they end at their next check");
                }
            }
        };
        let users =
            UsersResource::new(service, guard, revoke).with_lifecycle(self.lifecycle_sink());
        let users = match self.installed() {
            Ok(installed) if !installed.config.protected_usernames.is_empty() => {
                users.with_protected_usernames(installed.config.protected_usernames.iter().cloned())
            }
            _ => users,
        };
        #[cfg(feature = "livecell-fly-seaorm")]
        let users = match self
            .installed()
            .is_ok_and(|installed| installed.impersonation)
        {
            true => users.with_impersonation(self.path("impersonate")),
            false => users,
        };
        Ok(users)
    }

    /// 多租户管理页（默认按 `Account::Action::ManageTenants` 交由 `core::auth::Authorizer` 判定）。
    pub fn tenants_resource(&self) -> Result<TenantsResource, FlyAccountResourceError> {
        Ok(
            TenantsResource::new(self.service()?.clone(), self.account_guard()?)
                .tenancy(self.tenancy()),
        )
    }

    /// `with_guard` 写明的 guard，没写时取启动后 `AuthPlugin` 给账户的缺省 guard。
    fn account_guard(&self) -> Result<String, AccountError> {
        if let Some(guard) = self.guard() {
            return Ok(guard.as_str().to_owned());
        }
        Ok(self.installed()?.auth.guard().as_str().to_owned())
    }
}
