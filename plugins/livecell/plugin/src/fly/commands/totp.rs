use super::{account_target, accounts, require_user};
use crate::fly::FlyAccountPlugin;
use kxed_core::command::{prompt_secret, usage_error, Command, Output, Record};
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
    #[arg(required_unless = "id", help = "Login username")]
    username: Option<String>,
    #[arg(
        long,
        value_name = "ID",
        conflicts_with = "username",
        help = "Account id from fly user list; reaches rows whose stored username no longer matches by name"
    )]
    id: Option<i64>,
}

impl Command for TotpImport {
    async fn target(&self, ctx: &AppCtx) -> Result<Option<String>, AppErr> {
        account_target(ctx, self.username.as_deref(), self.id).await
    }

    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        require_user(ctx, self.username.as_deref(), self.id)
            .await
            .map(drop)
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let user = require_user(ctx, self.username.as_deref(), self.id)
            .await?
            .id;
        let accounts = accounts(ctx)?;
        let admin = accounts.require_admin()?;
        let text = prompt_secret("base32 TOTP secret", "Base32 TOTP secret: ").await?;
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
    #[arg(required_unless = "id", help = "Login username")]
    username: Option<String>,
    #[arg(
        long,
        value_name = "ID",
        conflicts_with = "username",
        help = "Account id from fly user list; reaches rows whose stored username no longer matches by name"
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
        let user = require_user(ctx, self.username.as_deref(), self.id)
            .await?
            .id;
        let accounts = accounts(ctx)?;
        accounts.require_admin()?.reset_totp(user).await?;
        Ok(Record::new()
            .field("user", user)
            .field("reset", true)
            .into())
    }
}

/// 只改写密文、不改变任何账户能否登录，可重复执行，所以不是 `destructive`。
#[derive(Command)]
#[command(
    name = "fly totp rekey",
    plugin = FlyAccountPlugin,
    about = "Re-encrypt stored TOTP secrets under the current key after a key rotation",
    long_about = "Run it after every process has restarted with the new app.key (or fly.accounts.totp_key) and still has the old key in app.previous_keys (or fly.accounts.totp_previous_keys). Secrets only an old key could open are re-encrypted under the current key; running it again changes nothing. Once it reports unreadable 0, no stored secret depends on the old key and the old key can be removed. Accounts counted as unreadable could not be opened by any configured key; reset them with fly totp reset."
)]
struct TotpRekey;

impl Command for TotpRekey {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(ctx)?;
        let report = accounts.require_admin()?.rekey_totp().await?;
        Ok(Record::new()
            .field("resealed", report.resealed)
            .field("unreadable", report.unreadable)
            .into())
    }
}
