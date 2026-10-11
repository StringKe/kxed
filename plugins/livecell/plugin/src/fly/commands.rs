//! Fly 账户的运维命令：开户、重置密码、建租户、管理成员与迁入 TOTP。写入经 `AccountService::admin`，
//! 与后台开户走同一套密码哈希与密钥加密；密码和密钥只从 stdin 读，不出现在 argv 与进程列表里。

use super::{FlyAccountPlugin, FlyAccounts};
use kxed_core::command::{usage_error, Command, Output, Record};
use kxed_core::{AppCtx, AppErr, ExposeSecret, SecretString, StatusCode};
use kxed_livecell_fly::account::{decode_totp_secret, AccountAdmin, AccountError, NewAccount};
use std::io::IsTerminal;
use std::sync::Arc;

kxed_core::command_group!("fly", "Manage Fly accounts");
kxed_core::command_group!("fly tenant", "Manage tenants");
kxed_core::command_group!("fly user", "Manage users");
kxed_core::command_group!("fly member", "Manage tenant members");
kxed_core::command_group!("fly totp", "Manage TOTP secrets");

#[derive(Command)]
#[command(
    name = "fly tenant create",
    plugin = FlyAccountPlugin,
    about = "Create a tenant; an existing tenant keeps its name"
)]
struct TenantCreate {
    #[arg(help = "Tenant id")]
    id: String,
    #[arg(help = "Display name")]
    name: String,
}

impl Command for TenantCreate {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(&ctx)?;
        admin(&accounts)?
            .create_tenant(&self.id, &self.name)
            .await
            .map_err(account_error)?;
        Ok(Record::new().field("tenant", self.id).into())
    }
}

#[derive(Command)]
#[command(
    name = "fly user create",
    plugin = FlyAccountPlugin,
    about = "Create an account; the password is the first line of stdin",
    long_about = "Redirect the password from a file or a password manager: app fly user create alice < password.txt, or pass show app/alice | app fly user create alice. Do not echo a literal password; it would stay in the shell history."
)]
struct UserCreate {
    #[arg(help = "Login username")]
    username: String,
    #[arg(long, help = "Display name; defaults to the username")]
    display_name: Option<String>,
}

impl Command for UserCreate {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(&ctx)?;
        let admin = admin(&accounts)?;
        let password = read_stdin("password").await?;
        let account = NewAccount {
            username: &self.username,
            display_name: self.display_name.as_deref().unwrap_or(&self.username),
            password: password.expose_secret(),
        };
        let id = admin.create_user(account).await.map_err(account_error)?;
        Ok(Record::new()
            .field("user", id)
            .field("username", self.username)
            .into())
    }
}

/// 原密码作废后无法撤回，所以是 `destructive`；密码只能经重定向传入，没有终端可确认，调用总要带 `--force`。
#[derive(Command)]
#[command(
    name = "fly user password",
    destructive,
    plugin = FlyAccountPlugin,
    about = "Reset the password of an account without its current password; the new password is the first line of stdin",
    long_about = "The sessions of the account end at their next check. The password comes from a file or a password manager, so there is no terminal to confirm on: app fly user password alice --force < password.txt."
)]
struct UserPassword {
    #[arg(help = "Login username")]
    username: String,
}

impl Command for UserPassword {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(&ctx)?;
        let admin = admin(&accounts)?;
        let user = user_id(admin, &self.username).await?;
        let password = read_stdin("password").await?;
        admin
            .set_password(user, password.expose_secret())
            .await
            .map_err(account_error)?;
        Ok(Record::new()
            .field("user", user)
            .field("reset", true)
            .into())
    }
}

#[derive(Command)]
#[command(
    name = "fly member add",
    plugin = FlyAccountPlugin,
    about = "Add an account to a tenant; an existing member keeps its role, so remove it first to change the role"
)]
struct MemberAdd {
    #[arg(help = "Login username")]
    username: String,
    #[arg(help = "Tenant id")]
    tenant: String,
    #[arg(help = "Member role")]
    role: String,
}

impl Command for MemberAdd {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(&ctx)?;
        let admin = admin(&accounts)?;
        let user = user_id(admin, &self.username).await?;
        admin
            .add_member(user, &self.tenant, &self.role)
            .await
            .map_err(account_error)?;
        Ok(Record::new()
            .field("user", user)
            .field("tenant", self.tenant)
            .field("role", self.role)
            .into())
    }
}

#[derive(Command)]
#[command(
    name = "fly member remove",
    destructive,
    plugin = FlyAccountPlugin,
    about = "Remove an account from a tenant; its sessions under that tenant end at their next check"
)]
struct MemberRemove {
    #[arg(help = "Login username")]
    username: String,
    #[arg(help = "Tenant id")]
    tenant: String,
}

impl Command for MemberRemove {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(&ctx)?;
        let admin = admin(&accounts)?;
        let user = user_id(admin, &self.username).await?;
        admin
            .remove_member(user, &self.tenant)
            .await
            .map_err(account_error)?;
        Ok(Record::new()
            .field("user", user)
            .field("tenant", self.tenant)
            .field("removed", true)
            .into())
    }
}

#[derive(Command)]
#[command(
    name = "fly member show",
    plugin = FlyAccountPlugin,
    about = "Show the role of an account in a tenant"
)]
struct MemberShow {
    #[arg(help = "Login username")]
    username: String,
    #[arg(help = "Tenant id")]
    tenant: String,
}

impl Command for MemberShow {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(&ctx)?;
        let admin = admin(&accounts)?;
        let user = user_id(admin, &self.username).await?;
        let role = admin
            .role(user, &self.tenant)
            .await
            .map_err(account_error)?
            .ok_or_else(|| {
                AppErr::not_found(format!(
                    "user {} is not a member of tenant {}",
                    self.username, self.tenant
                ))
            })?;
        Ok(Record::new()
            .field("user", user)
            .field("tenant", self.tenant)
            .field("role", role)
            .into())
    }
}

/// 不是 `destructive`：密钥只能经管道传入，这已经是显式意图，终端上的确认反而走不到读 stdin 那一步。
#[derive(Command)]
#[command(
    name = "fly totp import",
    plugin = FlyAccountPlugin,
    about = "Import a TOTP secret an older system already bound (base32, first line of stdin)",
    long_about = "The import clears the recovery codes and ends the sessions of the account. Redirect the secret from a file or a password manager: app fly totp import alice < secret.txt. Do not echo a literal secret; it would stay in the shell history."
)]
struct TotpImport {
    #[arg(help = "Login username")]
    username: String,
}

impl Command for TotpImport {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(&ctx)?;
        let admin = admin(&accounts)?;
        let user = user_id(admin, &self.username).await?;
        let text = read_stdin("base32 TOTP secret").await?;
        let secret = decode_totp_secret(text.expose_secret())
            .ok_or_else(|| usage_error("stdin is not a base32 TOTP secret"))?;
        admin
            .import_totp(user, &secret)
            .await
            .map_err(account_error)?;
        Ok(Record::new()
            .field("user", user)
            .field("imported", true)
            .into())
    }
}

fn accounts(ctx: &AppCtx) -> Result<Arc<FlyAccounts>, AppErr> {
    ctx.state::<FlyAccounts>()
        .ok_or_else(|| AppErr::unprocessable("FlyAccountPlugin has not published FlyAccounts"))
}

fn admin(accounts: &FlyAccounts) -> Result<&dyn AccountAdmin, AppErr> {
    accounts.admin().ok_or_else(|| {
        AppErr::unprocessable("the AccountService in use has no admin operations; FlyAccountPlugin::database(..) with SeaOrmAccountService provides them")
    })
}

async fn user_id(admin: &dyn AccountAdmin, username: &str) -> Result<i64, AppErr> {
    admin
        .find_user(username)
        .await
        .map_err(account_error)?
        .ok_or_else(|| AppErr::not_found(format!("user {username} does not exist")))
}

/// `AccountError` 的文案面向登录页；管理写入里 `Denied` 是目标账户不存在，`Conflict` 是用户名已占用或新密码不合长度要求。
fn account_error(error: AccountError) -> AppErr {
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

/// 交互终端上不回显输入要额外依赖，直接要求经管道或重定向传入。读到的行原地截掉换行后交给 `SecretString`，不留明文副本。
async fn read_stdin(what: &'static str) -> Result<SecretString, AppErr> {
    if std::io::stdin().is_terminal() {
        return Err(usage_error(format!("pipe the {what} on stdin")));
    }
    let mut line = tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).map(|_| line)
    })
    .await
    .map_err(AppErr::internal)?
    .map_err(|error| usage_error(format!("cannot read the {what} from stdin: {error}")))?;
    line.truncate(line.trim_end_matches(['\r', '\n']).len());
    if line.is_empty() {
        return Err(usage_error(format!("stdin is empty; pipe the {what}")));
    }
    Ok(SecretString::from(line))
}
