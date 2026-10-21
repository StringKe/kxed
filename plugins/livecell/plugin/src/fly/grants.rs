//! Fly 账户的角色就是当前租户的成员角色：`FlyAccountPlugin::seaorm` 与 `database` 缺省把 `FlyAccounts` 作为账户 guard 的
//! `GuardAccess`，`ctx.require_role("admin").await?` 判的是它。`with_access` 只在要自定义角色或权限时覆盖。

use super::FlyAccounts;
use kxed_core::access::{AccessError, Grants, GuardAccess};
use kxed_core::Identity;

/// 没选租户、不是成员或 service 没有管理面时没有角色；每次检查都重读成员表，移出租户或改角色在下一次检查时生效。
impl GuardAccess for FlyAccounts {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        let role = self
            .role_of_subject(Some(identity.subject()), identity.tenant())
            .await
            .map_err(|_| AccessError::Unavailable)?;
        Ok(Grants::roles_only(role)?)
    }
}
