//! `with_accounts()` 账户的 TOTP 运维：丢失验证器时清除两步验证，轮换 `app.key` 后重新加密密钥。

use super::accounts::{account_command, account_target, accounts, require_user};
use crate::auth::AuthPlugin;
use kxed_core::command::{Command, Output, Record};
use kxed_core::{AppCtx, AppErr};

kxed_core::command_group!(
    "auth totp",
    "Manage the TOTP of AuthPlugin::with_accounts() accounts"
);

account_command! {
    /// 认证不做邮件：用户丢了验证器又用完恢复码时，运维清除两步验证是唯一的恢复通道。清除后账户只凭密码登录，所以是 `destructive`。
    #[command(
        name = "auth totp reset",
        destructive,
        owners = [AuthPlugin],
        about = "Clear the TOTP secret and recovery codes of an account that lost its two-factor device; its tokens and sessions end at their next check",
        long_about = "After the reset the account signs in with its password alone and can enable TOTP again. Verify who is asking before you run it."
    )]
    struct TotpReset {
        #[arg(help = "Preview TOTP reset without modifying the database")]
        dry_run: bool,
    }
}

impl Command for TotpReset {
    async fn target(&mut self, ctx: &AppCtx) -> Result<Option<String>, AppErr> {
        account_target(ctx, self.username.as_deref(), &mut self.id).await
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
        if self.dry_run {
            return Ok(Record::new()
                .field("dry_run", true)
                .field("action", "would_reset_totp")
                .field("user", user.id)
                .field("username", user.username)
                .field("totp", user.totp_secret.is_some())
                .note("dry-run: TOTP secret and recovery codes were not cleared")
                .into());
        }
        let reset = accounts(ctx)?.reset_totp(user.id).await?;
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
    owners = [AuthPlugin],
    about = "Re-encrypt stored TOTP secrets under the current app.key after a key rotation",
    long_about = "Run it after every process has restarted with the new app.key and still has the old key in app.previous_keys. Secrets only an old key could open are re-encrypted under the current key; running it again changes nothing. Once it reports unreadable 0, no stored secret depends on the old key and the old key can be removed. Accounts counted as unreadable could not be opened by any configured key; reset them with auth totp reset."
)]
struct TotpRekey {
    #[arg(help = "Scan stored TOTP secrets and report counts without modifying the database")]
    dry_run: bool,
}

impl Command for TotpRekey {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(ctx)?;
        if self.dry_run {
            let mut would_rekey = 0u64;
            let mut up_to_date = 0u64;
            let mut unreadable = 0u64;
            let mut after = None;
            loop {
                let rows = accounts.list_users(after, 500).await?;
                let Some(last) = rows.last() else {
                    break;
                };
                after = Some(last.id);
                for row in rows {
                    let Some(sealed) = row.totp_secret else {
                        continue;
                    };
                    if !accounts.readable(row.id, &sealed) {
                        unreadable += 1;
                    } else if accounts.reseal(row.id, &sealed)?.is_some() {
                        would_rekey += 1;
                    } else {
                        up_to_date += 1;
                    }
                }
            }
            return Ok(Record::new()
                .field("dry_run", true)
                .field("action", "would_rekey_totp")
                .field("would_rekey", would_rekey)
                .field("up_to_date", up_to_date)
                .field("unreadable", unreadable)
                .note("dry-run: no TOTP secrets were re-encrypted")
                .into());
        }
        let report = accounts.rekey_totp().await?;
        Ok(Record::new()
            .field("rekeyed", report.rekeyed)
            .field("unreadable", report.unreadable)
            .into())
    }
}
