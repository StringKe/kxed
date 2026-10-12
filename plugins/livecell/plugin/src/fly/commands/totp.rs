use super::{accounts, input, require_user};
use crate::fly::FlyAccountPlugin;
use kxed_core::command::{usage_error, Command, Output, Record};
use kxed_core::{AppCtx, AppErr, ExposeSecret};
use kxed_livecell_fly::account::decode_totp_secret;

#[derive(Command)]
#[command(
    name = "fly totp import",
    plugin = FlyAccountPlugin,
    about = "Import a TOTP secret an older system already bound (base32; prompted on a terminal, otherwise the first line of stdin)",
    long_about = "The import clears the recovery codes and ends the sessions of the account. On a terminal the secret is prompted for without echo. In a script, redirect it from a file or a password manager: app fly totp import alice < secret.txt. Do not echo a literal secret; it would stay in the shell history."
)]
struct TotpImport {
    #[arg(help = "Login username")]
    username: String,
}

impl Command for TotpImport {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(&ctx)?;
        let admin = accounts.require_admin()?;
        let user = admin.require_user(&self.username).await?;
        let text = input::totp_secret().await?;
        let secret = decode_totp_secret(text.expose_secret())
            .ok_or_else(|| usage_error("the input is not a base32 TOTP secret"))?;
        admin.import_totp(user, &secret).await?;
        Ok(Record::new()
            .field("user", user)
            .field("imported", true)
            .into())
    }
}

/// 认证不做邮件：用户丢了验证器又用完恢复码时，管理员清除第二因素是唯一的恢复通道。清除后账户只凭密码登录，所以是 `destructive`。
#[derive(Command)]
#[command(
    name = "fly totp reset",
    destructive,
    plugin = FlyAccountPlugin,
    about = "Clear the TOTP secret and recovery codes of an account that lost its second factor; its sessions end at their next check",
    long_about = "After the reset the account signs in with its password alone and can enable TOTP again on its account page. Verify who is asking before you run it."
)]
struct TotpReset {
    #[arg(help = "Login username")]
    username: String,
}

impl Command for TotpReset {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        require_user(ctx, &self.username).await
    }

    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(&ctx)?;
        let admin = accounts.require_admin()?;
        let user = admin.require_user(&self.username).await?;
        admin.reset_totp(user).await?;
        Ok(Record::new()
            .field("user", user)
            .field("reset", true)
            .into())
    }
}
