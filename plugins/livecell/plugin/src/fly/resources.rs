//! Fly 内置成员页与用户管理页的接线：两个 Resource 读写 `FlyAccounts` 那一份账户 service，与 `fly` 运维命令走同一个管理面，
//! 只认这套账户所属 guard 的 viewer；用户管理页删除账户后与 `fly user delete` 一样立即撤销它的认证记录。

use super::FlyAccounts;
use kxed_livecell_fly::account::{
    AccountError, MembersResource, OperatorsError, TenantRoles, UsersResource,
};
use kxed_plugin_auth::RevokeScope;
use std::fmt;

/// [`FlyAccounts::users_resource`] 的失败：账户还没接好、`Operators` 不能用或没有登记、`R` 与登记的角色不同。都在 `with_panels` 回调里让启动失败。
#[derive(Debug)]
#[non_exhaustive]
pub enum UsersResourceError {
    Account(AccountError),
    Operators(OperatorsError),
    /// 没有 `with_operators` 登记开放范围。
    NoOperators,
    /// `R` 不是 `with_roles` 登记的角色：`fly member` 命令与页面会按两份清单判定管理员。
    RolesMismatch,
}

impl fmt::Display for UsersResourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Account(error) => error.fmt(f),
            Self::Operators(error) => error.fmt(f),
            Self::NoOperators => f.write_str("users_resource needs the operators registered with with_operators(Operators { tenant, roles })"),
            Self::RolesMismatch => f.write_str("users_resource::<R>() names roles other than the ones registered with with_roles::<R>(); use the same TenantRoles type"),
        }
    }
}

impl std::error::Error for UsersResourceError {}

impl From<AccountError> for UsersResourceError {
    fn from(error: AccountError) -> Self {
        Self::Account(error)
    }
}

impl From<OperatorsError> for UsersResourceError {
    fn from(error: OperatorsError) -> Self {
        Self::Operators(error)
    }
}

impl FlyAccounts {
    /// 本租户成员页，`R` 是应用的租户角色（与 `with_roles` 登记的相同），其中的管理员角色能打开它。service 与缺省 guard 在 `FlyAccountPlugin` 启动时才确定，
    /// 在 `with_panels` 回调里或启动之后调用；之前调用返回 `Unavailable`，`with_guard` 写明了 guard 且 service 已给出时不受限。
    pub fn members_resource<R: TenantRoles>(&self) -> Result<MembersResource<R>, AccountError> {
        Ok(MembersResource::new(
            self.service()?.clone(),
            self.account_guard()?,
        ))
    }

    /// 全站用户管理页，只对当前在 `with_operators` 登记的租户里、角色属于登记的运维角色的人开放；「开通租户」给新租户的第一个管理员
    /// `R` 里排在最前的管理员角色。`R` 要与 `with_roles` 登记的相同。调用时机同 [`Self::members_resource`]。
    pub fn users_resource<R: TenantRoles>(&self) -> Result<UsersResource<R>, UsersResourceError> {
        let operators = self
            .registered_operators()
            .ok_or(UsersResourceError::NoOperators)?;
        if self.registered_roles() != Some(R::ROLES) {
            return Err(UsersResourceError::RolesMismatch);
        }
        let service = self.service()?.clone();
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
        Ok(UsersResource::new(
            service,
            self.account_guard()?,
            operators,
            revoke,
        )?)
    }

    /// `with_guard` 写明的 guard，没写时取启动后 `AuthPlugin` 给账户的缺省 guard。
    fn account_guard(&self) -> Result<String, AccountError> {
        if let Some(guard) = self.guard() {
            return Ok(guard.as_str().to_owned());
        }
        Ok(self.installed()?.auth.guard().as_str().to_owned())
    }
}
