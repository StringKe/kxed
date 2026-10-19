//! Fly 内置账户页与成员页的接线：两个 Resource 读写 `FlyAccounts` 那一份账户 service，与 `fly` 运维命令走同一个管理面。

use super::FlyAccounts;
use kxed_livecell_fly::account::{AccountError, AccountsResource, MembersResource};

impl FlyAccounts {
    /// 本租户成员页，`managers` 是能管理成员的角色，例如 `["admin"]`。service 在 `FlyAccountPlugin` 启动时才填入，
    /// 在 `with_panels` 回调里或启动之后调用；之前调用返回 `Unavailable`。
    pub fn members_resource(
        &self,
        managers: impl IntoIterator<Item = impl Into<String>>,
    ) -> Result<MembersResource, AccountError> {
        Ok(MembersResource::new(self.service()?.clone(), managers))
    }

    /// 全站账户页，只对当前在 `tenant` 里、角色是 `role` 的运维开放；调用时机同 [`Self::members_resource`]。
    pub fn accounts_resource(
        &self,
        tenant: impl Into<String>,
        role: impl Into<String>,
    ) -> Result<AccountsResource, AccountError> {
        Ok(AccountsResource::new(self.service()?.clone(), tenant, role))
    }
}
