//! `with_accounts()` 账户表的运维命令，写法与 Fly 的 `fly user`、`fly totp` 相近：认证不做邮件，忘记密码与丢失验证器都由运维在这里恢复。
//! 指定账户可以用用户名，也可以用 `auth user list` 给出的 `--id`；密码不出现在 argv 与进程列表里，读法见 `kxed_core::command::prompt_password`。

use crate::accounts::AccountTable;
use crate::{users, AppCtxAuth, AuthPlugin, SeaOrmAccounts, MIN_PASSWORD_CHARS};
use kxed_core::command::{
    assert_page_limits, empty_page, page_of, prompt_password, usage_error, Command, Output, Record,
    Table,
};
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_plugin_seaorm::DatabaseCapability;

kxed_core::command_group!(
    "auth user",
    "Manage the accounts of AuthPlugin::with_accounts()"
);

const ACCOUNTS_NOT_REGISTERED: &str = "auth_accounts_not_registered";

/// 库只在进程内时命令进程看不到服务进程的账户，先以 503 拒绝；没用 `with_accounts()` 时没有账户表可管。
pub(super) fn accounts(ctx: &AppCtx) -> Result<SeaOrmAccounts, AppErr> {
    DatabaseCapability::require_shared(ctx)?;
    if ctx.state::<AccountTable>().is_none() {
        return Err(AppErr::unprocessable(
            "AuthPlugin was registered without with_accounts(); auth user and auth totp manage the kxed_users table it creates",
        )
        .with_code(ACCOUNTS_NOT_REGISTERED));
    }
    ctx.accounts()
}

/// 用户名按规整后的形式查；规整规则加入之前写入的行按用户名查不到，用 `--id` 指定。
pub(super) async fn require_user(
    ctx: &AppCtx,
    username: Option<&str>,
    id: Option<i64>,
) -> Result<users::Model, AppErr> {
    let accounts = accounts(ctx)?;
    let (found, named) = match (id, username) {
        (Some(id), _) => (accounts.find_by_id(id).await?, format!("id {id}")),
        (None, Some(name)) => (accounts.find_by_username(name).await?, name.to_owned()),
        (None, None) => return Err(usage_error("pass a username or --id")),
    };
    found.ok_or_else(|| {
        AppErr::new(
            StatusCode::NOT_FOUND,
            format!("user {named} does not exist"),
        )
    })
}

/// 破坏性命令确认提示里的目标：解析到的账户 id 与库里存的用户名，与 Fly 的 `fly user` 命令同一写法。
/// 解析到的 id 写回 `id`：`require_user` 先按 id 查，`run` 改的就是提示里那一行，按名字只解析这一次。
pub(super) async fn account_target(
    ctx: &AppCtx,
    username: Option<&str>,
    id: &mut Option<i64>,
) -> Result<Option<String>, AppErr> {
    let user = require_user(ctx, username, *id).await?;
    *id = Some(user.id);
    Ok(Some(format!("user {} {:?}", user.id, user.username)))
}

/// 关闭注册入口的应用由运维建第一个账户；用户名占用在提示密码之前报出。
#[derive(Command)]
#[command(
    name = "auth user create",
    owners = [AuthPlugin],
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
        let id = created_id(&principal.subject)?;
        let user = created_user(accounts(ctx)?.find_by_id(id).await?)?;
        Ok(Record::new()
            .field("user", user.id)
            .field("username", user.username)
            .into())
    }
}

/// `register` 签出的 subject 是新账户 id 的十进制写法；读不回来是账户表的不变式被破坏，这时账户已经提交。
pub(super) fn created_id(subject: &str) -> Result<i64, AppErr> {
    subject.parse().map_err(AppErr::invariant)
}

pub(super) fn created_user(found: Option<users::Model>) -> Result<users::Model, AppErr> {
    found.ok_or_else(|| AppErr::invariant("the created account is gone"))
}

/// `--id` 的说明，`auth user` 与 `auth totp` 的按账户命令共用。
macro_rules! account_command {
    ($($body:tt)*) => {
        kxed_core::username_or_id_command! {
            "Account id from auth user list; reaches rows whose stored username no longer matches by name",
            $($body)*
        }
    };
}
pub(super) use account_command;

account_command! {
    /// 原密码作废后无法撤回，所以是 `destructive`：终端上先确认再提示新密码，管道下新密码占用 stdin，要带 `--force`。
    #[command(
        name = "auth user password",
        destructive,
        owners = [AuthPlugin],
        about = "Reset the password of an account without its current password",
        long_about = "The tokens and sessions of the account end at their next check. On a terminal the command asks for confirmation, then prompts for the new password twice without echo; the prompt states the minimum length. In a script the new password is the first line of stdin and --force is required: app auth user password alice --force < password.txt."
    )]
    struct UserPassword;
}

impl Command for UserPassword {
    async fn target(&mut self, ctx: &AppCtx) -> Result<Option<String>, AppErr> {
        account_target(ctx, self.username.as_deref(), &mut self.id).await
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
        let password = prompt_password(MIN_PASSWORD_CHARS).await?;
        let changed = accounts(ctx)?.set_password(user.id, password).await?;
        Ok(Record::new()
            .field("user", user.id)
            .field("reset", changed.is_some())
            .into())
    }
}

account_command! {
    #[command(
        name = "auth user show",
        owners = [AuthPlugin],
        about = "Show an account by username or --id; `user` is the account id that auth session list and auth session revoke take as the subject"
    )]
    struct UserShow;
}

impl Command for UserShow {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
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
    owners = [AuthPlugin],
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
            .list_users(self.after, self.limit as u64 + 1)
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

account_command! {
    /// 停用后已签出的 token 与 session 随安全戳一起失效，对正在使用的人是立即登出，所以是 `destructive`。
    #[command(
        name = "auth user disable",
        destructive,
        owners = [AuthPlugin],
        about = "Disable an account: it can no longer sign in and its tokens and sessions end at their next check; its data stays"
    )]
    struct UserDisable;
}

impl Command for UserDisable {
    async fn target(&mut self, ctx: &AppCtx) -> Result<Option<String>, AppErr> {
        account_target(ctx, self.username.as_deref(), &mut self.id).await
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        set_disabled(ctx, self.username.as_deref(), self.id, true).await
    }
}

account_command! {
    #[command(
        name = "auth user enable",
        owners = [AuthPlugin],
        about = "Let a disabled account sign in again; tokens and sessions from before it was disabled stay ended"
    )]
    struct UserEnable;
}

impl Command for UserEnable {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        set_disabled(ctx, self.username.as_deref(), self.id, false).await
    }
}

account_command! {
    /// 账户行、恢复码与认证记录一起删掉，无法撤回，所以是 `destructive`。
    #[command(
        name = "auth user delete",
        destructive,
        owners = [AuthPlugin],
        about = "Delete an account with its recovery codes and end its tokens and sessions; the username can be registered again",
        long_about = "When rows of your own tables still reference the account id through a foreign key, the command fails with account_referenced and changes nothing; delete those rows first."
    )]
    struct UserDelete;
}

impl Command for UserDelete {
    async fn target(&mut self, ctx: &AppCtx) -> Result<Option<String>, AppErr> {
        account_target(ctx, self.username.as_deref(), &mut self.id).await
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
        let deleted = accounts(ctx)?.delete_user(user.id).await?;
        Ok(Record::new()
            .field("user", user.id)
            .field("deleted", deleted)
            .into())
    }
}

async fn set_disabled(
    ctx: &AppCtx,
    username: Option<&str>,
    id: Option<i64>,
    disabled: bool,
) -> Result<Output, AppErr> {
    let user = require_user(ctx, username, id).await?;
    accounts(ctx)?.set_disabled(user.id, disabled).await?;
    Ok(Record::new()
        .field("user", user.id)
        .field("disabled", disabled)
        .into())
}
