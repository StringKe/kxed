use super::dry_run::{
    preview_member_add, preview_member_remove, preview_member_update, ROLE_CONFLICT_CODE,
};
use super::{account_command, account_target, accounts, require_user};
use crate::livecell::fly::account_error::{LAST_MANAGER_CODE, MEMBER_NOT_FOUND_CODE};
use crate::livecell::fly::admin::{check_names, check_tenant_id};
use crate::livecell::fly::{FlyAccountPlugin, FlyAccounts};
use kxed_core::command::{assert_page_limits, empty_page, page_of, Command, Output, Record, Table};
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_livecell::fly::account::{AccountRecord, MemberRecord};

fn not_a_member(username: &str, tenant: &str) -> AppErr {
    AppErr::new(
        StatusCode::NOT_FOUND,
        format!("user {username} is not a member of tenant {tenant}"),
    )
    .with_code(MEMBER_NOT_FOUND_CODE)
}

account_command! {
    /// 角色是具名选项：角色与用户名都是自由字符串，位置参数写反时调用方脚本会被静默解析成另一组参数。
    #[command(
        name = "fly member add",
        owners = [FlyAccountPlugin],
        about = "Add an account to an existing tenant; an existing member keeps its role, use fly member update to change it"
    )]
    struct MemberAdd {
        #[arg(help = "Tenant id")]
        tenant: String,
        #[arg(long, value_name = "ROLE", help = "Member role")]
        role: String,
        #[arg(help = "Preview adding the member without modifying the database")]
        dry_run: bool,
    }
}

impl Command for MemberAdd {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        check_tenant_id(&self.tenant)?;
        check_names(&[self.role.as_str()])?;
        let accounts = accounts(ctx)?;
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
        let admin = accounts.command_admin()?;
        admin.require_tenant(&self.tenant).await?;
        let before = admin.find_role_in_tenant(user.id, &self.tenant).await?;
        if self.dry_run {
            return preview_member_add(&user, self.tenant, self.role, before);
        }
        let added = match before {
            None => {
                admin
                    .add_member_in_tenant(user.id, &self.tenant, &self.role)
                    .await?
            }
            Some(_) => false,
        };
        // 输出回读到的角色：已有成员与并发的另一条命令都可能让它不是这次请求的那个。
        let role = admin
            .find_role_in_tenant(user.id, &self.tenant)
            .await?
            .ok_or_else(|| not_a_member(&user.identifier, &self.tenant))?;
        if role != self.role {
            return Err(AppErr::conflict(format!(
                "user {} is already a member of tenant {} with role {role}; nothing was changed, run `fly member update {} --id {} --role {}` to change the role",
                user.identifier, self.tenant, self.tenant, user.id, self.role
            ))
            .with_code(ROLE_CONFLICT_CODE));
        }
        Ok(Record::new()
            .field("user", user.id)
            .field("tenant", self.tenant)
            .field("role", role)
            .field("added", added)
            .into())
    }
}

async fn check_last_manager(
    accounts: &FlyAccounts,
    user: &AccountRecord,
    tenant: &str,
    current_role: &str,
    new_role: Option<&str>,
    (roles, allow_no_manager): (&[String], bool),
) -> Result<(), AppErr> {
    if allow_no_manager || roles.is_empty() {
        return Ok(());
    }
    let managers: Vec<_> = roles.iter().map(String::as_str).collect();
    check_names(&managers)?;
    if !managers.contains(&current_role) {
        return Ok(());
    }
    if new_role.is_some_and(|role| managers.contains(&role)) {
        return Ok(());
    }
    let admin = accounts.command_admin()?;
    let mut after = None;
    loop {
        let page = admin.list_members_in_tenant(tenant, after, 256).await?;
        let Some(last) = page.last() else {
            break;
        };
        after = Some(last.account.id);
        if page
            .iter()
            .any(|m| m.account.id != user.id && managers.contains(&m.role.as_str()))
        {
            return Ok(());
        }
    }
    Err(AppErr::new(
        StatusCode::CONFLICT,
        format!(
            "user {} is the last member of tenant {tenant} holding {}; nothing was changed, pass --allow-no-manager to leave the tenant without a manager",
            user.identifier,
            managers.join(" or ")
        ),
    )
    .with_code(LAST_MANAGER_CODE))
}

account_command! {
    /// 不是 `destructive`：改角色不结束会话、不丢数据，再运行一次就改回来。
    #[command(
        name = "fly member update",
        owners = [FlyAccountPlugin],
        about = "Change the role of a tenant member; the new role applies at the account's next check"
    )]
    struct MemberUpdate {
        #[arg(help = "Tenant id")]
        tenant: String,
        #[arg(long, value_name = "ROLE", help = "New member role")]
        role: String,
        #[arg(long = "manager-role", value_name = "ROLE", help = "Check before writing that another member retains one of these roles. Repeat for each role. No roles are assumed.")]
        manager_roles: Vec<String>,
        #[arg(conflicts_with = "manager_roles", help = "Apply the change even when it leaves the tenant without a manager")]
        allow_no_manager: bool,
        #[arg(help = "Preview updating the member role without modifying the database")]
        dry_run: bool,
    }
}

impl Command for MemberUpdate {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        check_names(&[self.role.as_str()])?;
        let accounts = accounts(ctx)?;
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
        let before = accounts
            .command_admin()?
            .find_role_in_tenant(user.id, &self.tenant)
            .await?
            .ok_or_else(|| not_a_member(&user.identifier, &self.tenant))?;
        let updated = before != self.role;
        check_last_manager(
            &accounts,
            &user,
            &self.tenant,
            &before,
            Some(&self.role),
            (&self.manager_roles, self.allow_no_manager),
        )
        .await?;
        if self.dry_run {
            return Ok(preview_member_update(&user, self.tenant, before, self.role));
        }
        if updated {
            accounts
                .command_admin()?
                .update_member_in_tenant(user.id, &self.tenant, &self.role)
                .await?;
        }
        Ok(Record::new()
            .field("user", user.id)
            .field("tenant", self.tenant)
            .field("role", self.role)
            .field("updated", updated)
            .into())
    }
}

account_command! {
    #[command(
        name = "fly member remove",
        destructive,
        owners = [FlyAccountPlugin],
        about = "Remove an account from a tenant; its sessions under that tenant end at their next check"
    )]
    struct MemberRemove {
        #[arg(help = "Tenant id")]
        tenant: String,
        #[arg(long = "manager-role", value_name = "ROLE", help = "Check before writing that another member retains one of these roles. Repeat for each role. No roles are assumed.")]
        manager_roles: Vec<String>,
        #[arg(conflicts_with = "manager_roles", help = "Remove the member even when it leaves the tenant without a manager")]
        allow_no_manager: bool,
        #[arg(help = "Preview removing the member without modifying the database")]
        dry_run: bool,
    }
}

impl Command for MemberRemove {
    /// 写错的用户名、写错的租户 id 与本来就不是成员的账户，都在确认提示之前以 404 结束。
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
        let accounts = accounts(ctx)?;
        let role = accounts
            .command_admin()?
            .find_role_in_tenant(user.id, &self.tenant)
            .await?;
        role.map(drop)
            .ok_or_else(|| not_a_member(&user.identifier, &self.tenant))
    }

    async fn target(&mut self, ctx: &AppCtx) -> Result<Option<String>, AppErr> {
        account_target(ctx, self.username.as_deref(), &mut self.id).await
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
        let accounts = accounts(ctx)?;
        let admin = accounts.command_admin()?;
        let before = admin
            .find_role_in_tenant(user.id, &self.tenant)
            .await?
            .ok_or_else(|| not_a_member(&user.identifier, &self.tenant))?;
        check_last_manager(
            &accounts,
            &user,
            &self.tenant,
            &before,
            None,
            (&self.manager_roles, self.allow_no_manager),
        )
        .await?;
        if self.dry_run {
            return Ok(preview_member_remove(&user, self.tenant, before));
        }
        admin.remove_member_in_tenant(user.id, &self.tenant).await?;
        Ok(Record::new()
            .field("user", user.id)
            .field("tenant", self.tenant)
            .field("removed", true)
            .into())
    }
}

#[derive(Command)]
#[command(
    name = "fly member list",
    owners = [FlyAccountPlugin],
    about = "List the members of a tenant with their roles by account id; when the result ends with `next`, pass it as --after to read the following page"
)]
struct MemberList {
    #[arg(help = "Tenant id")]
    tenant: String,
    #[arg(
        long,
        value_name = "ID",
        help = "Only list members whose account id is greater than this one"
    )]
    after: Option<i64>,
    #[arg(long, default = 64, range = 1..=256, help = "Rows per page")]
    limit: usize,
}

const _: () = assert_page_limits(64, 256);

impl Command for MemberList {
    /// 写错的租户 id 是带 code 的 404，不是看上去正常的空表。
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(ctx)?;
        let admin = accounts.command_admin()?;
        admin.require_tenant(&self.tenant).await?;
        let read = admin.list_members_in_tenant(&self.tenant, self.after, self.limit as u64 + 1);
        let (page, more) = page_of(read.await?, self.limit);
        let next = page
            .last()
            .filter(|_| more)
            .map(|last| last.account.id.to_string());
        let mut table = Table::new(["user", "username", "display_name", "role", "disabled"])
            .empty(empty_page("members", self.after.is_some()))
            .paged(next);
        for MemberRecord { account, role } in page {
            table.push((
                account.id,
                account.identifier,
                account.display_name,
                role,
                account.disabled,
            ));
        }
        Ok(table.into())
    }
}

account_command! {
    #[command(
        name = "fly member show",
        owners = [FlyAccountPlugin],
        about = "Show the role of an account in a tenant"
    )]
    struct MemberShow {
        #[arg(help = "Tenant id")]
        tenant: String,
    }
}

impl Command for MemberShow {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
        let accounts = accounts(ctx)?;
        let role = accounts
            .command_admin()?
            .find_role_in_tenant(user.id, &self.tenant)
            .await?
            .ok_or_else(|| not_a_member(&user.identifier, &self.tenant))?;
        Ok(Record::new()
            .field("user", user.id)
            .field("tenant", self.tenant)
            .field("role", role)
            .into())
    }
}
