//! Fly 内置成员页与用户管理页的接线：两个 Resource 读写 `FlyAccounts` 那一份账户 service，与 `fly` 运维命令走同一个管理面，只认这套账户所属 guard 的 viewer；用户管理页删除账户后与 `fly user delete` 一样立即撤销它的认证记录。

use super::FlyAccounts;
use crate::auth::RevokeScope;
use kxed_livecell::fly::account::{
    AccountError, MembersResource, OperatorsError, TenantRoles, TenantsResource, UsersResource,
};
use std::fmt;

/// [`FlyAccounts::members_resource`] 与 [`FlyAccounts::users_resource`] 的失败：账户还没接好、没有 `with_roles` 登记、`R` 与登记的角色不同，用户管理页另有 `Operators` 不能用或没有登记。都在 `with_panels` 回调里让启动失败。
#[derive(Debug)]
#[non_exhaustive]
pub enum FlyAccountResourceError {
    Account(AccountError),
    Operators(OperatorsError),
    /// 没有 `with_operators` 登记开放范围。
    OperatorsNotRegistered,
    /// 没有 `with_roles` 登记租户角色：`fly member` 命令不知道哪些是管理员角色；与 handler 的 500 `fly_roles_not_registered` 同一种缺失。
    RolesNotRegistered,
    /// `R` 不是 `with_roles` 登记的角色：`fly member` 命令与页面会按两份清单判定管理员。
    RolesMismatch,
}

impl fmt::Display for FlyAccountResourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Account(error) => error.fmt(f),
            Self::Operators(error) => error.fmt(f),
            Self::OperatorsNotRegistered => f.write_str("users_resource and tenants_resource need the operators registered with with_operators(Operators::new(roles)) or Operators::in_tenant(tenant, roles)"),
            Self::RolesNotRegistered => f.write_str("members_resource::<R>(), users_resource::<R>() and tenants_resource::<R>() need the tenant roles registered with with_roles::<R>() on FlyAccounts or on FlyAccountPlugin::seaorm(..)/database(..)"),
            Self::RolesMismatch => f.write_str("the resource names roles other than the ones registered with with_roles::<R>(); use the same TenantRoles type"),
        }
    }
}

impl std::error::Error for FlyAccountResourceError {}

impl From<AccountError> for FlyAccountResourceError {
    fn from(error: AccountError) -> Self {
        Self::Account(error)
    }
}

impl From<OperatorsError> for FlyAccountResourceError {
    fn from(error: OperatorsError) -> Self {
        Self::Operators(error)
    }
}

impl FlyAccounts {
    /// 本租户成员页，`R` 是 `with_roles` 登记的租户角色，其中的管理员角色能打开它；不在 `R` 里的角色（运维角色与未登记角色）在这一页里不归租户管理员管。
    /// service 与缺省 guard 在 `FlyAccountPlugin` 启动时才确定，在 `with_panels` 回调里或启动之后调用；之前调用返回 `Unavailable`，`with_guard` 写明了 guard 且 service 已给出时不受限。
    pub fn members_resource<R: TenantRoles>(
        &self,
    ) -> Result<MembersResource<R>, FlyAccountResourceError> {
        self.require_roles::<R>()?;
        Ok(
            MembersResource::new(self.service()?.clone(), self.account_guard()?)
                .with_lifecycle(self.lifecycle_sink()),
        )
    }

    /// 全站用户管理页，只对当前在 `with_operators` 登记的租户里、角色属于登记的运维角色的人开放。
    /// `R` 的要求与调用时机同 [`Self::members_resource`]。
    pub fn users_resource<R: TenantRoles>(
        &self,
    ) -> Result<UsersResource<R>, FlyAccountResourceError> {
        self.require_roles::<R>()?;
        let service = self.service()?.clone();
        let guard = self.account_guard()?;
        let accounts = self.clone();
        let revoke = move |user: i64| {
            let accounts = accounts.clone();
            async move {
                // 账户行已删，validator 查不到账户照样让会话失效；撤销只是立即清掉认证记录，失败记 warn 不改结论。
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
        let operators = self.operators().cloned();
        let operators = operators.ok_or(FlyAccountResourceError::OperatorsNotRegistered)?;
        let users = UsersResource::<R>::new(service, guard, operators, revoke)?
            .with_lifecycle(self.lifecycle_sink());
        let users = match self.installed() {
            Ok(installed) if !installed.config.protected_usernames.is_empty() => {
                users.with_protected_usernames(installed.config.protected_usernames.iter().cloned())
            }
            _ => users,
        };
        // 模拟登录要从 Fly 的 SeaORM 账户表读目标的安全戳，没有这张表时不给这个动作；没登记 `Policy<AuthPrincipal>` 时确认页只会是 500，也不给。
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

    /// 多租户管理页（仅 `Tenancy::Multi` 生效，自动对齐本句柄 `tenancy_mode()`）：列表、详情与开通新租户并指派首位管理员。
    pub fn tenants_resource<R: TenantRoles>(
        &self,
    ) -> Result<TenantsResource<R>, FlyAccountResourceError> {
        self.require_roles::<R>()?;
        let operators = self
            .operators()
            .cloned()
            .ok_or(FlyAccountResourceError::OperatorsNotRegistered)?;
        Ok(
            TenantsResource::<R>::new(self.service()?.clone(), self.account_guard()?, operators)?
                .tenancy(self.tenancy()),
        )
    }

    /// 页面与 `fly member` 命令按同一份清单判定管理员。
    fn require_roles<R: TenantRoles>(&self) -> Result<(), FlyAccountResourceError> {
        match self.registered_roles() {
            None => Err(FlyAccountResourceError::RolesNotRegistered),
            Some(roles) if roles != R::ROLES => Err(FlyAccountResourceError::RolesMismatch),
            Some(_) => Ok(()),
        }
    }

    /// `with_guard` 写明的 guard，没写时取启动后 `AuthPlugin` 给账户的缺省 guard。
    fn account_guard(&self) -> Result<String, AccountError> {
        if let Some(guard) = self.guard() {
            return Ok(guard.as_str().to_owned());
        }
        Ok(self.installed()?.auth.guard().as_str().to_owned())
    }
}
