//! Fly 内置成员页与用户管理页的接线：两个 Resource 读写 `FlyAccounts` 那一份账户 service，与 `fly` 运维命令走同一个管理面，
//! 只认这套账户所属 guard 的 viewer；用户管理页删除账户后与 `fly user delete` 一样立即撤销它的认证记录。

use super::FlyAccounts;
use kxed_livecell_fly::account::{
    AccountError, MembersResource, Operators, OperatorsError, TenantRoles, UsersResource,
};
use kxed_plugin_auth::RevokeScope;
use std::fmt;

/// [`FlyAccounts::users_resource`] 的失败：账户还没接好，或 `Operators` 不能用。两种都在 `with_panels` 回调里让启动失败。
#[derive(Debug)]
#[non_exhaustive]
pub enum UsersResourceError {
    Account(AccountError),
    Operators(OperatorsError),
}

impl fmt::Display for UsersResourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Account(error) => error.fmt(f),
            Self::Operators(error) => error.fmt(f),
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
    /// 本租户成员页，`R` 是应用的租户角色，其中的管理者角色能打开它。service 与缺省 guard 在 `FlyAccountPlugin` 启动时才确定，
    /// 在 `with_panels` 回调里或启动之后调用；之前调用返回 `Unavailable`，`with_guard` 写明了 guard 且 service 已给出时不受限。
    pub fn members_resource<R: TenantRoles>(&self) -> Result<MembersResource<R>, AccountError> {
        Ok(MembersResource::new(
            self.service()?.clone(),
            self.account_guard()?,
        ))
    }

    /// 全站用户管理页，只对当前在 `operators.tenant` 里、角色属于 `operators.roles` 的运维开放；「开通租户」给新租户的第一个管理者
    /// `R` 里排在最前的管理者角色。调用时机同 [`Self::members_resource`]；运维角色与 `R` 里的角色同名或为空时返回 `Operators` 错误。
    pub fn users_resource<R: TenantRoles>(
        &self,
        operators: Operators<'_>,
    ) -> Result<UsersResource<R>, UsersResourceError> {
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
