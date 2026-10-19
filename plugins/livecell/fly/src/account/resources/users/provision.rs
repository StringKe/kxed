//! 开通租户：建一个新租户，并把已有账户设为它的第一个管理员。之后这个人在成员页自己加人，开通不必回到命令行。

use super::super::roles::TenantRoles;
use super::super::{denied, input_failure, Accounts};
use crate::account::{is_valid_account_name, is_valid_tenant_id, AccountError};
use crate::{ResourceError, ResourceErrorKind};
use kxed_livecell_sdui::cell_text;
use serde_json::Value;

/// 新租户的第一个管理员拿 `R::ROLES` 里排在最前的管理员角色；`R` 里没有管理员角色时不提供这个动作。
pub(super) fn role<R: TenantRoles>() -> Option<&'static str> {
    R::managers().first().copied()
}

fn field(data: &Value, name: &str) -> String {
    cell_text(data.get(name)).trim().to_owned()
}

/// 租户已存在时什么都不改，错误落在租户 id 上：已有租户的成员由它自己的管理员在成员页管。建租户与加第一个管理员在一个事务里，
/// 账户在查到之后被删除或任何一步失败时租户一并回滚，再点一次能重新开通，不会留下一个没有管理员的空租户。成功时返回开通的租户与账户。
pub(super) async fn run<R: TenantRoles>(
    accounts: &Accounts,
    data: &Value,
) -> Result<(String, i64), ResourceError> {
    let role = role::<R>().ok_or_else(denied)?;
    let (id, name) = (field(data, "tenant_id"), field(data, "tenant_name"));
    if !is_valid_tenant_id(&id) {
        return Err(input_failure(AccountError::InvalidName, "tenant_id"));
    }
    if !is_valid_account_name(&name) {
        return Err(input_failure(AccountError::InvalidName, "tenant_name"));
    }
    let admin = accounts.admin()?;
    let unknown = || {
        ResourceError::builtin(ResourceErrorKind::NotFound, "fly-members-unknown-user")
            .on_field("username")
    };
    let Some(user) = admin.user_id(&field(data, "username")).await? else {
        return Err(unknown());
    };
    let created = admin
        .create_tenant_with_member(&id, &name, user, role)
        .await;
    let created = created.map_err(|error| match error {
        AccountError::NotFound => unknown(),
        other => input_failure(other, "tenant_id"),
    })?;
    if created {
        return Ok((id, user));
    }
    let taken = ResourceError::builtin(ResourceErrorKind::Conflict, "fly-users-tenant-exists");
    Err(taken.on_field("tenant_id"))
}
