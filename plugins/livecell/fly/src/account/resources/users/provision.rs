//! 开通租户：建一个新租户，并把已有账户设为它的第一个管理者。之后这个人在成员页自己加人，开通不必回到命令行。

use super::super::roles::{managers, TenantRoles};
use super::super::{denied, input_failure, Accounts};
use crate::account::{is_valid_account_name, is_valid_tenant_id, AccountError};
use crate::{ResourceError, ResourceErrorKind};
use kxed_livecell_sdui::cell_text;
use serde_json::Value;

/// 新租户的第一个管理者拿 `R::ROLES` 里排在最前的管理者角色；`R` 里没有管理者角色时不提供这个动作。
pub(super) fn role<R: TenantRoles>() -> Option<&'static str> {
    managers::<R>().first().copied()
}

fn field(data: &Value, name: &str) -> String {
    cell_text(data.get(name)).trim().to_owned()
}

/// 租户已存在时什么都不改，错误落在租户 id 上：已有租户的成员由它自己的管理者在成员页管。建租户与加第一个管理者在一个事务里，
/// 第二步失败时租户一并回滚，再点一次能重新开通，不会被一个没有管理者的空租户挡住。
pub(super) async fn run<R: TenantRoles>(
    accounts: &Accounts,
    data: &Value,
) -> Result<(), ResourceError> {
    let role = role::<R>().ok_or_else(denied)?;
    let (id, name) = (field(data, "tenant_id"), field(data, "tenant_name"));
    if !is_valid_tenant_id(&id) {
        return Err(input_failure(AccountError::InvalidName, "tenant_id"));
    }
    if !is_valid_account_name(&name) {
        return Err(input_failure(AccountError::InvalidName, "tenant_name"));
    }
    let admin = accounts.admin()?;
    let Some(user) = admin.user_id(&field(data, "username")).await? else {
        let unknown =
            ResourceError::builtin(ResourceErrorKind::NotFound, "fly-members-unknown-user");
        return Err(unknown.on_field("username"));
    };
    let created = admin
        .create_tenant_with_member(&id, &name, user, role)
        .await;
    if created.map_err(|error| input_failure(error, "tenant_id"))? {
        return Ok(());
    }
    let taken = ResourceError::builtin(ResourceErrorKind::Conflict, "fly-users-tenant-exists");
    Err(taken.on_field("tenant_id"))
}
