//! `with_accounts()` 账户的 TOTP 运维：丢失第二因素时清除，轮换 `app.key` 后重新加密密钥。

use super::accounts::{account_target, accounts, require_user};
use crate::AuthPlugin;
use kxed_core::command::{Command, Output, Record};
use kxed_core::{AppCtx, AppErr};

kxed_core::command_group!(
    "auth totp",
    "Manage the TOTP of AuthPlugin::with_accounts() accounts"
);

/// 认证不做邮件：用户丢了验证器又用完恢复码时，运维清除第二因素是唯一的恢复通道。清除后账户只凭密码登录，所以是 `destructive`。
#[derive(Command)]
#[command(
    name = "auth totp reset",
    destructive,
    plugin = AuthPlugin,
    about = "Clear the TOTP secret and recovery codes of an account that lost its second factor; its tokens and sessions end at their next check",
    long_about = "After the reset the account signs in with its password alone and can enable TOTP again. Verify who is asking before you run it."
)]
struct TotpReset {
    #[arg(required_unless = "id", help = "Login username")]
    username: Option<String>,
    #[arg(
        long,
        value_name = "ID",
        conflicts_with = "username",
        help = "Account id from auth user list; reaches rows whose stored username no longer matches by name"
    )]
    id: Option<i64>,
}

impl Command for TotpReset {
    async fn target(&self, ctx: &AppCtx) -> Result<Option<String>, AppErr> {
        account_target(ctx, self.username.as_deref(), self.id).await
    }

    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        require_user(ctx, self.username.as_deref(), self.id)
            .await
            .map(drop)
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
        let reset = accounts(ctx)?.reset_totp(&user.id.to_string()).await?;
        Ok(Record::new()
            .field("user", user.id)
            .field("reset", reset)
            .into())
    }
}

/// 只改写密文、不改变任何账户能否登录，可重复执行，所以不是 `destructive`。
#[derive(Command)]
#[command(
    name = "auth totp rekey",
    plugin = AuthPlugin,
    about = "Re-encrypt stored TOTP secrets under the current app.key after a key rotation",
    long_about = "Run it after every process has restarted with the new app.key and still has the old key in app.previous_keys. Secrets only an old key could open are re-encrypted under the current key; running it again changes nothing. Once it reports unreadable 0, no stored secret depends on the old key and the old key can be removed. Accounts counted as unreadable could not be opened by any configured key; reset them with auth totp reset."
)]
struct TotpRekey;

impl Command for TotpRekey {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let report = accounts(ctx)?.rekey_totp().await?;
        Ok(Record::new()
            .field("resealed", report.resealed)
            .field("unreadable", report.unreadable)
            .into())
    }
}
