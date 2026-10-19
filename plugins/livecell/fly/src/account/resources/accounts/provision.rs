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

/// 租户已存在时什么都不改，错误落在租户 id 上：已有租户的成员由它自己的管理者在成员页管。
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
    if admin.find_tenant(&id).await?.is_some() {
        let taken =
            ResourceError::builtin(ResourceErrorKind::Conflict, "fly-accounts-tenant-exists");
        return Err(taken.on_field("tenant_id"));
    }
    let Some(user) = admin.user_id(&field(data, "username")).await? else {
        let unknown =
            ResourceError::builtin(ResourceErrorKind::NotFound, "fly-members-unknown-user");
        return Err(unknown.on_field("username"));
    };
    admin
        .create_tenant(&id, &name)
        .await
        .map_err(|error| input_failure(error, "tenant_id"))?;
    admin.add_member(user, &id, role).await?;
    Ok(())
}
