use super::{account_target, accounts, require_user};
use crate::fly::{account_error_of, FlyAccountPlugin};
use kxed_core::command::{
    assert_page_limits, empty_page, page_of, prompt_password, Command, Output, Record, Table,
};
use kxed_core::{AppCtx, AppErr, ExposeSecret};
use kxed_livecell_fly::account::{valid_account_name, AccountError, AccountRecord, NewAccount};
use kxed_plugin_auth::RevokeScope;

#[derive(Command)]
#[command(
    name = "fly user create",
    plugin = FlyAccountPlugin,
    about = "Create an account; the password is prompted on a terminal, otherwise read from the first line of stdin",
    long_about = "On a terminal the password is prompted for twice without echo, and the prompt states the minimum length (12 characters with SeaOrmAccountService). In a script, redirect it from a file or a password manager: app fly user create alice < password.txt, or pass show app/alice | app fly user create alice. Do not echo a literal password; it would stay in the shell history."
)]
struct UserCreate {
    #[arg(help = "Login username")]
    username: String,
    #[arg(long, help = "Display name; defaults to the username")]
    display_name: Option<String>,
}

impl Command for UserCreate {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(ctx)?;
        let admin = accounts.require_admin()?;
        let display_name = self.display_name.as_deref().unwrap_or(&self.username);
        // 先于密码提示：名字不合规与用户名占用不必等输完两遍密码才知道。
        if !valid_account_name(&self.username) || !valid_account_name(display_name) {
            return Err(account_error_of(AccountError::InvalidName));
        }
        if admin.find_user(&self.username).await?.is_some() {
            return Err(account_error_of(AccountError::UsernameTaken));
        }
        let password = prompt_password(admin.min_password_chars()).await?;
        let account = NewAccount {
            username: &self.username,
            display_name,
            password: password.expose_secret(),
        };
        let id = admin.create_user(account).await?;
        // service 可能规整用户名（参考实现转小写、全角转半角），输出存下的写法。
        let stored = admin.show_user(&self.username).await?;
        let username = stored.map_or(self.username, |record| record.username);
        Ok(Record::new()
            .field("user", id)
            .field("username", username)
            .into())
    }
}

/// 原密码作废后无法撤回，所以是 `destructive`：终端上先确认再提示新密码，管道下新密码占用 stdin，要带 `--force`。
#[derive(Command)]
#[command(
    name = "fly user password",
    destructive,
    plugin = FlyAccountPlugin,
    about = "Reset the password of an account without its current password",
    long_about = "The sessions of the account end at their next check. On a terminal the command asks for confirmation, then prompts for the new password twice without echo; the prompt states the minimum length. In a script the new password is the first line of stdin and --force is required: app fly user password alice --force < password.txt."
)]
struct UserPassword {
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

impl Command for UserPassword {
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
        let password = prompt_password(admin.min_password_chars()).await?;
        admin.set_password(user, password.expose_secret()).await?;
        Ok(Record::new()
            .field("user", user)
            .field("reset", true)
            .into())
    }
}

#[derive(Command)]
#[command(
    name = "fly user show",
    plugin = FlyAccountPlugin,
    about = "Show an account by username or --id; `user` is the account id that auth sessions and auth revoke take as the subject"
)]
struct UserShow {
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

impl Command for UserShow {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let found = require_user(ctx, self.username.as_deref(), self.id).await?;
        Ok(Record::new()
            .field("user", found.id)
            .field("username", found.username)
            .field("display_name", found.display_name)
            .field("disabled", found.disabled)
            .field("totp", found.totp_enabled)
            .into())
    }
}

#[derive(Command)]
#[command(
    name = "fly user list",
    plugin = FlyAccountPlugin,
    about = "List accounts by id; when the result ends with `next`, pass it as --after to read the following page"
)]
struct UserList {
    #[arg(
        long,
        value_name = "ID",
        help = "Only list accounts whose id is greater than this one"
    )]
    after: Option<i64>,
    #[arg(long, default = 64, range = 1..=256, help = "Rows per page")]
    limit: usize,
}

const _: () = assert_page_limits(64, 256);

impl Command for UserList {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(ctx)?;
        let admin = accounts.require_admin()?;
        // 多取一个只为判断后面还有没有：有才给出 `next`，脚本读到 `null` 就停。
        let read = admin.list_users(self.after, self.limit as u64 + 1);
        let (page, more) = page_of(read.await?, self.limit);
        let next = page.last().filter(|_| more).map(|last| last.id.to_string());
        let mut table = Table::new(["user", "username", "display_name", "disabled", "totp"])
            .empty(empty_page("accounts", self.after.is_some()))
            .paged(next);
        for AccountRecord {
            id,
            username,
            display_name,
            disabled,
            totp_enabled,
        } in page
        {
            table.push((id, username, display_name, disabled, totp_enabled));
        }
        Ok(table.into())
    }
}

/// 停用后已有的会话随安全戳一起失效，对正在使用的人是立即登出，所以是 `destructive`。
#[derive(Command)]
#[command(
    name = "fly user disable",
    destructive,
    plugin = FlyAccountPlugin,
    about = "Disable an account: it can no longer sign in and its sessions end at their next check; memberships and data stay"
)]
struct UserDisable {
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

impl Command for UserDisable {
    async fn target(&self, ctx: &AppCtx) -> Result<Option<String>, AppErr> {
        account_target(ctx, self.username.as_deref(), self.id).await
    }

    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        require_user(ctx, self.username.as_deref(), self.id)
            .await
            .map(drop)
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        set_disabled(ctx, self.username.as_deref(), self.id, true).await
    }
}

#[derive(Command)]
#[command(
    name = "fly user enable",
    plugin = FlyAccountPlugin,
    about = "Let a disabled account sign in again; sessions from before it was disabled stay ended"
)]
struct UserEnable {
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

impl Command for UserEnable {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        set_disabled(ctx, self.username.as_deref(), self.id, false).await
    }
}

/// 账户行、成员关系与第二因素一起删除，无法撤回，所以是 `destructive`；只想让人登录不上用 `fly user disable`。
#[derive(Command)]
#[command(
    name = "fly user delete",
    destructive,
    plugin = FlyAccountPlugin,
    about = "Delete an account with its memberships and second factor; its sessions are revoked and the username can be used again",
    long_about = "Rows that the application keeps for this account id (orders, audit entries) stay. When such rows reference the account through a foreign key, the command fails with account_referenced and changes nothing; delete or reassign those rows first. To keep the account but stop sign-ins, use fly user disable."
)]
struct UserDelete {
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

impl Command for UserDelete {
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
        accounts.require_admin()?.delete_user(user).await?;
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
) -> Result<Output, AppErr> {
    let user = require_user(ctx, username, id).await?.id;
    let accounts = accounts(ctx)?;
    accounts
        .require_admin()?
        .set_disabled(user, disabled)
        .await?;
    Ok(Record::new()
        .field("user", user)
        .field("disabled", disabled)
        .into())
}
