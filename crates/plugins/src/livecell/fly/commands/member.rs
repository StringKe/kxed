use super::dry_run::{
    preview_member_add, preview_member_remove, preview_member_update, resolve_managers,
    ROLE_CONFLICT_CODE,
};
use super::{account_command, account_target, accounts, require_user};
use crate::livecell::fly::account_error::{LAST_MANAGER_CODE, MEMBER_NOT_FOUND_CODE};
use crate::livecell::fly::admin::{check_names, check_tenant_id};
use crate::livecell::fly::{FlyAccountPlugin, FlyAccounts};
use kxed_core::command::{
    assert_page_limits, empty_page, page_of, usage_error, Command, Output, Record, Table,
};
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_livecell::fly::account::{AccountRecord, ManagerGuard, MemberRecord};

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

/// 登记了 `with_roles` 时 `--role` 只收登记的角色（运维租户另收运维角色）：写错大小写不会静默生成一个没有权限的角色。没有登记时不限。
fn check_role(accounts: &FlyAccounts, tenant: &str, role: &str) -> Result<(), AppErr> {
    let Some(allowed) = accounts.role_choices_rejecting(tenant, role) else {
        return Ok(());
    };
    Err(usage_error(format!(
        "--role {role} is not a role registered for tenant {tenant}; choose one of: {}",
        allowed.join(", ")
    )))
}

impl Command for MemberAdd {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        check_tenant_id(&self.tenant)?;
        check_names(&[self.role.as_str()])?;
        let accounts = accounts(ctx)?;
        check_role(&accounts, &self.tenant, &self.role)?;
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
            .ok_or_else(|| not_a_member(&user.username, &self.tenant))?;
        if role != self.role {
            return Err(AppErr::conflict(format!(
                "user {} is already a member of tenant {} with role {role}; nothing was changed, run `fly member update {} --id {} --role {}` to change the role",
                user.username, self.tenant, self.tenant, user.id, self.role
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

/// 管理员角色缺省取 `with_roles` 登记的 `TenantRoles`，`--manager-role` 覆盖它，`--allow-no-manager` 有意允许清空管理员；没有登记又没写这两个参数时不猜，以 64 结束。`role` 为新角色，`None` 是移出。
async fn change(
    ctx: &AppCtx,
    user: &AccountRecord,
    tenant: &str,
    role: Option<&str>,
    (overrides, allow_no_manager): (&[String], bool),
) -> Result<(), AppErr> {
    let accounts = accounts(ctx)?;
    let managers = resolve_managers(&accounts, overrides, allow_no_manager)?;
    // 登记的清单在预检与 start 里已确认非空，空清单只来自 `--allow-no-manager`。
    let guard = ManagerGuard::keep(&managers).unwrap_or(ManagerGuard::ALLOW_NONE);
    let admin = accounts.command_admin()?.with_manager_guard(guard);
    let changed = match role {
        Some(role) => admin.update_member_in_tenant(user.id, tenant, role).await,
        None => admin.remove_member_in_tenant(user.id, tenant).await,
    };
    match changed {
        Ok(()) => Ok(()),
        Err(error) if error.code() == Some(LAST_MANAGER_CODE) => Err(AppErr::conflict(format!(
            "user {} is the last member of tenant {tenant} holding {}; nothing was changed, pass --allow-no-manager to leave the tenant without a manager",
            user.username,
            managers.join(" or ")
        ))
        .with_code(LAST_MANAGER_CODE)),
        Err(error) if error.code() == Some(MEMBER_NOT_FOUND_CODE) => {
            Err(not_a_member(&user.username, tenant))
        }
        Err(error) => Err(error),
    }
}

account_command! {
    /// 不是 `destructive`：改角色不结束会话、不丢数据，再运行一次就改回来。
    #[command(
        name = "fly member update",
        owners = [FlyAccountPlugin],
        about = "Change the role of a tenant member; the new role applies at the account's next check, and a change that would leave the tenant without a manager is refused"
    )]
    struct MemberUpdate {
        #[arg(help = "Tenant id")]
        tenant: String,
        #[arg(long, value_name = "ROLE", help = "New member role")]
        role: String,
        #[arg(long = "manager-role", value_name = "ROLE", help = "A role that manages the tenant, repeated for each one; overrides the manager roles of the registered TenantRoles")]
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
        check_role(&accounts, &self.tenant, &self.role)?;
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
        let before = accounts
            .command_admin()?
            .find_role_in_tenant(user.id, &self.tenant)
            .await?
            .ok_or_else(|| not_a_member(&user.username, &self.tenant))?;
        let updated = before != self.role;
        if self.dry_run {
            let guard = (self.manager_roles.as_slice(), self.allow_no_manager);
            return preview_member_update(&accounts, &user, self.tenant, before, self.role, guard)
                .await;
        }
        if updated {
            let role = Some(self.role.as_str());
            let guard = (self.manager_roles.as_slice(), self.allow_no_manager);
            change(ctx, &user, &self.tenant, role, guard).await?;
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
        about = "Remove an account from a tenant; its sessions under that tenant end at their next check, and a removal that would leave the tenant without a manager is refused"
    )]
    struct MemberRemove {
        #[arg(help = "Tenant id")]
        tenant: String,
        #[arg(long = "manager-role", value_name = "ROLE", help = "A role that manages the tenant, repeated for each one; overrides the manager roles of the registered TenantRoles")]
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
            .ok_or_else(|| not_a_member(&user.username, &self.tenant))
    }

    async fn target(&mut self, ctx: &AppCtx) -> Result<Option<String>, AppErr> {
        account_target(ctx, self.username.as_deref(), &mut self.id).await
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
        if self.dry_run {
            let accounts = accounts(ctx)?;
            let before = accounts
                .command_admin()?
                .find_role_in_tenant(user.id, &self.tenant)
                .await?
                .ok_or_else(|| not_a_member(&user.username, &self.tenant))?;
            let guard = (self.manager_roles.as_slice(), self.allow_no_manager);
            return preview_member_remove(&accounts, &user, self.tenant, before, guard).await;
        }
        // `check` 之后成员关系可能已被另一条命令移除：这时报不是成员，不报 `removed`。
        let guard = (self.manager_roles.as_slice(), self.allow_no_manager);
        change(ctx, &user, &self.tenant, None, guard).await?;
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
                account.username,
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
            .ok_or_else(|| not_a_member(&user.username, &self.tenant))?;
        Ok(Record::new()
            .field("user", user.id)
            .field("tenant", self.tenant)
            .field("role", role)
            .into())
    }
}
