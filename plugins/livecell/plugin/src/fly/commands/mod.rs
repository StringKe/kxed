//! Fly 账户的运维命令：开户、查询、停用、重置密码、建租户、管理成员与 TOTP 的迁入、清除和换密钥后的重新加密。写入经 `AccountService::admin`，
//! 与后台开户走同一套密码哈希与密钥加密；密码和密钥不出现在 argv 与进程列表里，读法见 `kxed_core::command::prompt_password`。

mod member;
mod tenant;
mod totp;
mod user;

use super::FlyAccounts;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

kxed_core::command_group!("fly", "Manage Fly accounts");
kxed_core::command_group!("fly tenant", "Manage tenants");
kxed_core::command_group!("fly user", "Manage users");
kxed_core::command_group!("fly member", "Manage tenant members");
kxed_core::command_group!("fly totp", "Manage TOTP secrets");

/// 账户表在 `SeaOrmPlugin` 的库里时先判定它是不是内存库：命令进程在自己的空库上开户会报成功，服务进程却查不到。
/// 自定义 `AccountService` 的存储不经 `SeaOrmPlugin`，无从判定。
fn accounts(ctx: &AppCtx) -> Result<Arc<FlyAccounts>, AppErr> {
    #[cfg(feature = "fly-database")]
    kxed_plugin_seaorm::DatabaseCapability::require_shared(ctx)?;
    ctx.state::<FlyAccounts>().ok_or_else(|| {
        AppErr::unprocessable("FlyAccountPlugin has not published FlyAccounts")
            .with_code("fly_accounts_not_registered")
    })
}

/// 破坏性命令的 `check`：目标账户不存在时在确认提示之前以 404 结束。
async fn require_user(ctx: &AppCtx, username: &str) -> Result<(), AppErr> {
    let accounts = accounts(ctx)?;
    let admin = accounts.require_admin()?;
    admin.require_user(username).await.map(drop)
}
