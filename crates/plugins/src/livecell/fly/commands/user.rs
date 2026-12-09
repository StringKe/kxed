use super::{account_command, account_target, accounts, require_user};
use crate::auth::RevokeScope;
use crate::livecell::fly::{account_error_of, FlyAccountPlugin};
use kxed_core::command::{
    assert_page_limits, empty_page, page_of, prompt_password, usage_error, Command, Output, Record,
    Table,
};
use kxed_core::{AppCtx, AppErr, ExposeSecret};
use kxed_livecell::fly::account::{is_valid_account_name, AccountError, AccountRecord, NewAccount};

#[derive(Command)]
#[command(
    name = "fly user create",
    owners = [FlyAccountPlugin],
    about = "Create an account; the password is prompted on a terminal, otherwise read from the first line of stdin",
    long_about = "On a terminal the password is prompted for twice without echo, and the prompt states the minimum length (12 characters with SeaOrmAccountService). In a script, redirect it from a file or a password manager: app fly user create alice < password.txt, or pass show app/alice | app fly user create alice. Do not echo a literal password; it would stay in the shell history."
)]
struct UserCreate {
    #[arg(help = "Login username")]
    username: String,
    #[arg(long, help = "Display name; defaults to the username")]
    display_name: Option<String>,
    #[arg(
        help = "Preview account creation without prompting for a password or writing to the database"
    )]
    dry_run: bool,
}

impl Command for UserCreate {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(ctx)?;
        let admin = accounts.command_admin()?;
        let display_name = self.display_name.as_deref().unwrap_or(&self.username);
        // 先于密码提示：名字不合规与用户名占用不必等输完两遍密码才知道。
        if !is_valid_account_name(&self.username) || !is_valid_account_name(display_name) {
            return Err(account_error_of(AccountError::InvalidName));
        }
        if admin.find_user_id(&self.username).await?.is_some() {
            return Err(account_error_of(AccountError::UsernameTaken));
        }
        if self.dry_run {
            return Ok(Record::new()
                .field("dry_run", true)
                .field("action", "would_create")
                .field("username", self.username.as_str())
                .field("display_name", display_name)
                .note("dry-run: no account was created")
                .into());
        }
        let password = prompt_password(admin.min_password_chars()).await?;
        let account = NewAccount {
            username: &self.username,
            display_name,
            password: password.expose_secret(),
        };
        let id = admin.create_user(account).await?;
        // service 可能规整用户名（参考实现转小写、全角转半角），输出存下的写法。
        let stored = admin.find_by_username(&self.username).await?;
        let username = stored.map_or(self.username, |record| record.identifier);
        Ok(Record::new()
            .field("user", id)
            .field("username", username)
            .into())
    }
}

account_command! {
    /// 原密码作废后无法撤回，所以是 `destructive`：终端上先确认再提示新密码，管道下新密码占用 stdin，要带 `--force`。
    #[command(
        name = "fly user password",
        destructive,
        owners = [FlyAccountPlugin],
        about = "Reset the password of an account without its current password",
        long_about = "The sessions of the account end at their next check. On a terminal the command asks for confirmation, then prompts for the new password twice without echo; the prompt states the minimum length. In a script the new password is the first line of stdin and --force is required: app fly user password alice --force < password.txt."
    )]
    struct UserPassword {
        #[arg(help = "Preview password reset without prompting for a password or modifying the database")]
        dry_run: bool,
    }
}

impl Command for UserPassword {
    async fn target(&mut self, ctx: &AppCtx) -> Result<Option<String>, AppErr> {
        account_target(ctx, self.username.as_deref(), &mut self.id).await
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
        if self.dry_run {
            return Ok(Record::new()
                .field("dry_run", true)
                .field("action", "would_reset_password")
                .field("user", user.id)
                .field("username", user.identifier)
                .note("dry-run: password was not changed and sessions remain valid")
                .into());
        }
        let accounts = accounts(ctx)?;
        let admin = accounts.command_admin()?;
        let password = prompt_password(admin.min_password_chars()).await?;
        admin.set_password(user.id, password).await?;
        Ok(Record::new()
            .field("user", user.id)
            .field("reset", true)
            .into())
    }
}

account_command! {
    #[command(
        name = "fly user show",
        owners = [FlyAccountPlugin],
        about = "Show an account by username or --id; `user` is the account id that auth session list and auth session revoke take as the subject"
    )]
    struct UserShow;
}

impl Command for UserShow {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let found = require_user(ctx, self.username.as_deref(), self.id).await?;
        Ok(Record::new()
            .field("user", found.id)
            .field("username", found.identifier)
            .field("display_name", found.display_name)
            .field("disabled", found.disabled)
            .field("totp", found.totp_enabled)
            .into())
    }
}

#[derive(Command)]
#[command(
    name = "fly user list",
    owners = [FlyAccountPlugin],
    about = "List accounts by id, or by username with --prefix; when the result ends with `next`, pass it as --after to read the following page"
)]
struct UserList {
    #[arg(
        long,
        value_name = "TEXT",
        help = "Only list accounts whose username starts with this text, compared after the same NFKC, lowercasing and trimming, in username order"
    )]
    prefix: Option<String>,
    #[arg(
        long,
        value_name = "CURSOR",
        help = "Continue after the `next` of the previous page: an account id, or a username with --prefix"
    )]
    after: Option<String>,
    #[arg(long, default = 64, range = 1..=256, help = "Rows per page")]
    limit: usize,
}

const _: () = assert_page_limits(64, 256);

impl Command for UserList {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(ctx)?;
        let admin = accounts.command_admin()?;
        // 多取一个只为判断后面还有没有：有才给出 `next`，脚本读到 `null` 就停。
        let limit = self.limit as u64 + 1;
        let after = self.after.as_deref();
        let read = match self.prefix.as_deref() {
            Some(prefix) => admin.list_users_by_prefix(prefix, after, limit).await?,
            None => {
                let after = after
                    .map(|id| {
                        id.parse::<i64>().map_err(|_| {
                            usage_error("--after takes an account id without --prefix")
                        })
                    })
                    .transpose()?;
                admin.list_users(after, limit).await?
            }
        };
        let (page, more) = page_of(read, self.limit);
        let next = page.last().filter(|_| more).map(|last| match self.prefix {
            Some(_) => last.identifier.clone(),
            None => last.id.to_string(),
        });
        let mut table = Table::new(["user", "username", "display_name", "disabled", "totp"])
            .empty(empty_page("accounts", self.after.is_some()))
            .paged(next);
        for AccountRecord {
            id,
            identifier: username,
            display_name,
            disabled,
            totp_enabled,
            ..
        } in page
        {
            table.push((id, username, display_name, disabled, totp_enabled));
        }
        Ok(table.into())
    }
}

account_command! {
    /// 停用后已有的会话随安全戳一起失效，对正在使用的人是立即登出，所以是 `destructive`。
    #[command(
        name = "fly user disable",
        destructive,
        owners = [FlyAccountPlugin],
        about = "Disable an account: it can no longer sign in and its sessions end at their next check; memberships and data stay"
    )]
    struct UserDisable {
        #[arg(help = "Preview disabling the account without modifying the database")]
        dry_run: bool,
    }
}

impl Command for UserDisable {
    async fn target(&mut self, ctx: &AppCtx) -> Result<Option<String>, AppErr> {
        account_target(ctx, self.username.as_deref(), &mut self.id).await
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        set_disabled(ctx, self.username.as_deref(), self.id, true, self.dry_run).await
    }
}

account_command! {
    #[command(
        name = "fly user enable",
        owners = [FlyAccountPlugin],
        about = "Let a disabled account sign in again; sessions from before it was disabled stay ended"
    )]
    struct UserEnable {
        #[arg(help = "Preview enabling the account without modifying the database")]
        dry_run: bool,
    }
}

impl Command for UserEnable {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        set_disabled(ctx, self.username.as_deref(), self.id, false, self.dry_run).await
    }
}

account_command! {
    /// 账户行、成员关系与两步验证一起删除，无法撤回，所以是 `destructive`；只想让人登录不上用 `fly user disable`。
    #[command(
        name = "fly user delete",
        destructive,
        owners = [FlyAccountPlugin],
        about = "Delete an account with its memberships and two-factor secret; its sessions are revoked and the username can be used again",
        long_about = "Rows that the application keeps for this account id (orders, audit entries) stay. When such rows reference the account through a foreign key, the command fails with account_referenced and changes nothing; delete or reassign those rows first. To keep the account but stop sign-ins, use fly user disable."
    )]
    struct UserDelete {
        #[arg(help = "Preview account deletion without modifying the database")]
        dry_run: bool,
    }
}

impl Command for UserDelete {
    async fn target(&mut self, ctx: &AppCtx) -> Result<Option<String>, AppErr> {
        account_target(ctx, self.username.as_deref(), &mut self.id).await
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
        if self.dry_run {
            return Ok(Record::new()
                .field("dry_run", true)
                .field("action", "would_delete")
                .field("user", user.id)
                .field("username", user.identifier)
                .field("totp", user.totp_enabled)
                .note("dry-run: account was not deleted and sessions were not revoked")
                .into());
        }
        let user = user.id;
        let accounts = accounts(ctx)?;
        accounts.command_admin()?.delete_user(user).await?;
        // 账户行已删，validator 查不到账户照样让 session 失效；撤销只是立即清掉认证记录，失败记 warn 不改结论。
        let revoked = match accounts.installed() {
            Ok(installed) => installed
                .auth
                .revoke(&user.to_string(), RevokeScope::All)
                .await
                .map_err(|error| error.to_string()),
            Err(error) => Err(error.to_string()),
        };
        if let Err(error) = revoked {
            tracing::warn!(target: "kxed::livecell", %error, "the Fly account was deleted but revoking its sessions failed; they end at their next check");
        }
        Ok(Record::new()
            .field("user", user)
            .field("deleted", true)
            .into())
    }
}

async fn set_disabled(
    ctx: &AppCtx,
    username: Option<&str>,
    id: Option<i64>,
    disabled: bool,
    dry_run: bool,
) -> Result<Output, AppErr> {
    let user = require_user(ctx, username, id).await?;
    if dry_run {
        let action = if disabled {
            "would_disable"
        } else {
            "would_enable"
        };
        return Ok(Record::new()
            .field("dry_run", true)
            .field("action", action)
            .field("user", user.id)
            .field("username", user.identifier)
            .field("disabled", disabled)
            .field("changed", user.disabled != disabled)
            .note("dry-run: account status was not modified")
            .into());
    }
    let accounts = accounts(ctx)?;
    accounts
        .command_admin()?
        .set_disabled(user.id, disabled)
        .await?;
    Ok(Record::new()
        .field("user", user.id)
        .field("disabled", disabled)
        .into())
}
