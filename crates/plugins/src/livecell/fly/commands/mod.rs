//! Fly 账户的运维命令：开户、查询、停用、重置密码、建租户、管理成员与 TOTP 的迁入、清除和换密钥后的重新加密。
//! 写入经 `AccountService::admin_ref`，与后台开户走同一套密码哈希与密钥加密；密码和密钥不出现在 argv 与进程列表里，读法见 `kxed_core::command::prompt_password`。

mod dry_run;
mod member;
mod tenant;
#[cfg(test)]
mod tests;
mod totp;
mod user;

use super::admin::unknown_user;
use super::FlyAccounts;
use kxed_core::command::usage_error;
use kxed_core::{AppCtx, AppErr};
use kxed_livecell::fly::account::AccountRecord;
use std::sync::Arc;

kxed_core::command_group!("fly", "Manage Fly accounts");
kxed_core::command_group!("fly tenant", "Manage tenants");
kxed_core::command_group!("fly user", "Manage users");
kxed_core::command_group!("fly member", "Manage tenant members");
kxed_core::command_group!("fly totp", "Manage TOTP secrets");

/// 账户表在 `SeaOrmPlugin` 的库里时先判定它是不是内存库：命令进程在自己的空库上开户会报成功，服务进程却查不到。
/// 自定义 `AccountService` 的存储不经 `SeaOrmPlugin`，无从判定。
fn accounts(ctx: &AppCtx) -> Result<Arc<FlyAccounts>, AppErr> {
    #[cfg(feature = "livecell-fly-seaorm")]
    crate::seaorm::DatabaseCapability::require_shared(ctx)?;
    ctx.state::<FlyAccounts>().ok_or_else(|| {
        AppErr::unprocessable("FlyAccountPlugin has not published FlyAccounts")
            .with_code("fly_accounts_not_registered")
    })
}

/// 用户名按规整后的形式查；未规整且与其他账户冲突的存量行按用户名查不到，用 `fly user list` 给出的 `--id` 指定。
/// 破坏性命令经 [`account_target`] 在确认提示之前调它，目标账户不存在时不提示、直接以 404 结束。
async fn require_user(
    ctx: &AppCtx,
    username: Option<&str>,
    id: Option<i64>,
) -> Result<AccountRecord, AppErr> {
    let accounts = accounts(ctx)?;
    let admin = accounts.command_admin()?;
    let (found, named) = match (id, username) {
        (Some(id), _) => (admin.find_by_id(id).await?, format!("id {id}")),
        (None, Some(name)) => (admin.find_by_username(name).await?, name.to_owned()),
        (None, None) => return Err(usage_error("pass a username or --id")),
    };
    found.ok_or_else(|| unknown_user(&named))
}

/// 破坏性命令确认提示里的目标：解析到的账户 id 与库里存的用户名，运维回车前能核对改的是不是要改的那一行。
/// 解析到的 id 写回 `id`：`require_user` 先按 id 查，`run` 改的就是提示里那一行，按名字只解析这一次。
async fn account_target(
    ctx: &AppCtx,
    username: Option<&str>,
    id: &mut Option<i64>,
) -> Result<Option<String>, AppErr> {
    let user = require_user(ctx, username, *id).await?;
    *id = Some(user.id);
    Ok(Some(format!("user {} {:?}", user.id, user.identifier)))
}

/// `--id` 的说明，`fly user`、`fly member` 与 `fly totp` 的按账户命令共用。
macro_rules! account_command {
    ($($body:tt)*) => {
        kxed_core::username_or_id_command! {
            "Account id from fly user list; reaches rows whose stored username no longer matches by name",
            $($body)*
        }
    };
}
pub(crate) use account_command;
