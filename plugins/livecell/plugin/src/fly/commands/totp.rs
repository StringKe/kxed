use super::{accounts, input, require_user};
use crate::fly::FlyAccountPlugin;
use kxed_core::command::{usage_error, Command, Output, Record};
use kxed_core::{AppCtx, AppErr, ExposeSecret};
use kxed_livecell_fly::account::decode_totp_secret;

/// 迁入会覆盖已绑定的密钥、清掉恢复码并结束会话，无法撤回，所以是 `destructive`：终端上先确认再提示密钥，管道下密钥占用 stdin，要带 `--force`。
#[derive(Command)]
#[command(
    name = "fly totp import",
    destructive,
    plugin = FlyAccountPlugin,
    about = "Import a TOTP secret an older system already bound (base32; prompted on a terminal, otherwise the first line of stdin)",
    long_about = "The import replaces the TOTP secret the account already has, clears its recovery codes and ends its sessions. On a terminal the command asks for confirmation, then prompts for the secret without echo. In a script the secret is the first line of stdin and --force is required; redirect it from a file or a password manager: app fly totp import alice --force < secret.txt. Do not echo a literal secret; it would stay in the shell history."
)]
struct TotpImport {
    #[arg(help = "Login username")]
    username: String,
}

impl Command for TotpImport {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        require_user(ctx, &self.username).await
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(ctx)?;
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

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(ctx)?;
        let admin = accounts.require_admin()?;
        let user = admin.require_user(&self.username).await?;
        admin.reset_totp(user).await?;
        Ok(Record::new()
            .field("user", user)
            .field("reset", true)
            .into())
    }
}
