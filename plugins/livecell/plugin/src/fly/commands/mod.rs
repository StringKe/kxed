//! Fly 账户的运维命令：开户、查询、停用、重置密码、建租户、管理成员与 TOTP 的迁入和清除。写入经 `AccountService::admin`，
//! 与后台开户走同一套密码哈希与密钥加密；密码和密钥不出现在 argv 与进程列表里，读法见 `input`。

mod input;
mod member;
mod tenant;
mod totp;
mod user;

use super::FlyAccounts;
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_livecell_fly::account::{AccountAdmin, AccountError};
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
    ctx.state::<FlyAccounts>()
        .ok_or_else(|| AppErr::unprocessable("FlyAccountPlugin has not published FlyAccounts"))
}

async fn user_id(admin: &dyn AccountAdmin, username: &str) -> Result<i64, AppErr> {
    admin
        .find_user(username)
        .await
        .map_err(account_error_of)?
        .ok_or_else(|| unknown_user(username))
}

fn unknown_user(username: &str) -> AppErr {
    AppErr::not_found(format!("user {username} does not exist"))
}

/// 管理面返回的 `AccountError` 到 `AppErr`：`Denied` 是目标账户不存在（404），`Conflict` 是用户名已占用或新密码不合长度要求（409），
/// `Unavailable` 是 503（命令以 69 退出），`RateLimited` 是 429。`AccountError` 自己的文案面向登录页，这里换成管理面的说法。
pub fn account_error_of(error: AccountError) -> AppErr {
    match error {
        AccountError::Denied => AppErr::not_found("the account does not exist"),
        AccountError::Conflict => AppErr::conflict(
            "rejected: the username is already taken, or the password does not meet the account service's length rules",
        ),
        AccountError::Unavailable => {
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string())
        }
        AccountError::RateLimited => AppErr::new(StatusCode::TOO_MANY_REQUESTS, error.to_string()),
        _ => AppErr::unprocessable(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 退出码由状态码决定：存储不可用是 503（69），其余各自落在 404、409、429 与 422 上。
    #[test]
    fn account_errors_keep_their_status() {
        for (error, status) in [
            (AccountError::Denied, StatusCode::NOT_FOUND),
            (AccountError::Conflict, StatusCode::CONFLICT),
            (AccountError::Unavailable, StatusCode::SERVICE_UNAVAILABLE),
            (AccountError::RateLimited, StatusCode::TOO_MANY_REQUESTS),
            (
                AccountError::InvalidCredentials,
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
        ] {
            assert_eq!(account_error_of(error).status(), status, "{error:?}");
        }
    }
}
