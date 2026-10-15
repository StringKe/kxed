//! `with_accounts()` 账户表的运维命令，与 Fly 的 `fly user`、`fly totp` 同形：认证不做邮件，忘记密码与丢失第二因素都由运维在这里恢复。
//! 密码不出现在 argv 与进程列表里，读法见 `kxed_core::command::prompt_password`。

use crate::accounts::AccountTable;
use crate::{users, AppCtxAuth, AuthPlugin, SeaOrmAccounts, MIN_PASSWORD_CHARS};
use kxed_core::command::{
    assert_page_limits, empty_page, page_of, prompt_password, Command, Output, Record, Table,
};
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_plugin_seaorm::DatabaseCapability;

kxed_core::command_group!(
    "auth user",
    "Manage the accounts of AuthPlugin::with_accounts()"
);
kxed_core::command_group!(
    "auth totp",
    "Manage the TOTP of AuthPlugin::with_accounts() accounts"
);

const ACCOUNTS_NOT_REGISTERED: &str = "auth_accounts_not_registered";

/// 库只在进程内时命令进程看不到服务进程的账户，先以 503 拒绝；没用 `with_accounts()` 时没有账户表可管。
fn accounts(ctx: &AppCtx) -> Result<SeaOrmAccounts, AppErr> {
    DatabaseCapability::require_shared(ctx)?;
    if ctx.state::<AccountTable>().is_none() {
        return Err(AppErr::unprocessable(
            "AuthPlugin was registered without with_accounts(); auth user and auth totp manage the kxed_users table it creates",
        )
        .with_code(ACCOUNTS_NOT_REGISTERED));
    }
    ctx.accounts()
}

async fn require_user(ctx: &AppCtx, username: &str) -> Result<users::Model, AppErr> {
    accounts(ctx)?
        .find_by_username(username)
        .await?
        .ok_or_else(|| {
            AppErr::new(
                StatusCode::NOT_FOUND,
                format!("user {username} does not exist"),
            )
        })
}

/// 关闭注册入口的应用由运维建第一个账户；用户名占用在提示密码之前报出。
#[derive(Command)]
#[command(
    name = "auth user create",
    plugin = AuthPlugin,
    about = "Create an account; the password is prompted on a terminal, otherwise read from the first line of stdin",
    long_about = "On a terminal the password is prompted for twice without echo; the prompt states the minimum length. In a script, redirect it from a file or a password manager: app auth user create alice < password.txt. Do not echo a literal password; it would stay in the shell history."
)]
struct UserCreate {
    #[arg(help = "Login username")]
    username: String,
}

impl Command for UserCreate {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        if accounts(ctx)?
            .find_by_username(&self.username)
            .await?
            .is_some()
        {
            return Err(
                AppErr::new(StatusCode::CONFLICT, "username is already taken")
                    .with_code("username_taken"),
            );
        }
        Ok(())
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let password = prompt_password(MIN_PASSWORD_CHARS).await?;
        let principal = accounts(ctx)?.register(&self.username, password).await?;
        let user = accounts(ctx)?
            .find(&principal.subject)
            .await?
            .ok_or_else(|| AppErr::internal("the created account is gone"))?;
        Ok(Record::new()
            .field("user", user.id)
            .field("username", user.username)
            .into())
    }
}

/// 原密码作废后无法撤回，所以是 `destructive`：终端上先确认再提示新密码，管道下新密码占用 stdin，要带 `--force`。
#[derive(Command)]
#[command(
    name = "auth user password",
    destructive,
    plugin = AuthPlugin,
    about = "Reset the password of an account without its current password",
    long_about = "The tokens and sessions of the account end at their next check. On a terminal the command asks for confirmation, then prompts for the new password twice without echo; the prompt states the minimum length. In a script the new password is the first line of stdin and --force is required: app auth user password alice --force < password.txt."
)]
struct UserPassword {
    #[arg(help = "Login username")]
    username: String,
}

impl Command for UserPassword {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        require_user(ctx, &self.username).await.map(drop)
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let user = require_user(ctx, &self.username).await?;
        let password = prompt_password(MIN_PASSWORD_CHARS).await?;
        let subject = user.id.to_string();
        accounts(ctx)?.change_password(&subject, password).await?;
        Ok(Record::new()
            .field("user", user.id)
            .field("reset", true)
            .into())
    }
}

#[derive(Command)]
#[command(
    name = "auth user show",
    plugin = AuthPlugin,
    about = "Show an account by username; `user` is the account id that auth sessions and auth revoke take as the subject"
)]
struct UserShow {
    #[arg(help = "Login username")]
    username: String,
}

impl Command for UserShow {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let user = require_user(ctx, &self.username).await?;
        Ok(Record::new()
            .field("user", user.id)
            .field("username", user.username)
            .field("disabled", user.disabled)
            .field("totp", user.totp_secret.is_some())
            .into())
    }
}

#[derive(Command)]
#[command(
    name = "auth user list",
    plugin = AuthPlugin,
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
        // 多取一个只为判断后面还有没有：有才给出 `next`，脚本读到 `null` 就停。
        let read = accounts(ctx)?
            .list(self.after, self.limit as u64 + 1)
            .await?;
        let (page, more) = page_of(read, self.limit);
        let next = page.last().filter(|_| more).map(|last| last.id.to_string());
        let mut table = Table::new(["user", "username", "disabled", "totp"])
            .empty(empty_page("accounts", self.after.is_some()))
            .paged(next);
        for user in page {
            let totp = user.totp_secret.is_some();
            table.push((user.id, user.username, user.disabled, totp));
        }
        Ok(table.into())
    }
}

/// 停用后已签出的 token 与 session 随安全戳一起失效，对正在使用的人是立即登出，所以是 `destructive`。
#[derive(Command)]
#[command(
    name = "auth user disable",
    destructive,
    plugin = AuthPlugin,
    about = "Disable an account: it can no longer sign in and its tokens and sessions end at their next check; its data stays"
)]
struct UserDisable {
    #[arg(help = "Login username")]
    username: String,
}

impl Command for UserDisable {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        require_user(ctx, &self.username).await.map(drop)
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        set_disabled(ctx, &self.username, true).await
    }
}

#[derive(Command)]
#[command(
    name = "auth user enable",
    plugin = AuthPlugin,
    about = "Let a disabled account sign in again; tokens and sessions from before it was disabled stay ended"
)]
struct UserEnable {
    #[arg(help = "Login username")]
    username: String,
}

impl Command for UserEnable {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        set_disabled(ctx, &self.username, false).await
    }
}

/// 账户行、恢复码与认证记录一起删掉，无法撤回，所以是 `destructive`。
#[derive(Command)]
#[command(
    name = "auth user delete",
    destructive,
    plugin = AuthPlugin,
    about = "Delete an account with its recovery codes and end its tokens and sessions; the username can be registered again",
    long_about = "Rows of your own tables that reference the account id are not touched; delete them in the same maintenance window."
)]
struct UserDelete {
    #[arg(help = "Login username")]
    username: String,
}

impl Command for UserDelete {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        require_user(ctx, &self.username).await.map(drop)
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let user = require_user(ctx, &self.username).await?;
        let deleted = accounts(ctx)?.delete(&user.id.to_string()).await?;
        Ok(Record::new()
            .field("user", user.id)
            .field("deleted", deleted)
            .into())
    }
}

async fn set_disabled(ctx: &AppCtx, username: &str, disabled: bool) -> Result<Output, AppErr> {
    let user = require_user(ctx, username).await?;
    accounts(ctx)?
        .set_disabled(&user.id.to_string(), disabled)
        .await?;
    Ok(Record::new()
        .field("user", user.id)
        .field("disabled", disabled)
        .into())
}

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
    #[arg(help = "Login username")]
    username: String,
}

impl Command for TotpReset {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        require_user(ctx, &self.username).await.map(drop)
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let user = require_user(ctx, &self.username).await?;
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
