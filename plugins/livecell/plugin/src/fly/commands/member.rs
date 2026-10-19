use super::{account_command, account_target, accounts, require_user};
use crate::fly::account_error::MEMBER_NOT_FOUND_CODE;
use crate::fly::admin::{check_names, check_tenant_id};
use crate::fly::FlyAccountPlugin;
use kxed_core::command::{assert_page_limits, empty_page, page_of, Command, Output, Record, Table};
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_livecell_fly::account::{AccountRecord, MemberChange, MemberRecord};

/// 请求的角色与已有角色不同时 `AppErr` 的 code。
const ROLE_MISMATCH_CODE: &str = "fly_role_mismatch";

fn not_a_member(username: &str, tenant: &str) -> AppErr {
    AppErr::new(
        StatusCode::NOT_FOUND,
        format!("user {username} is not a member of tenant {tenant}"),
    )
    .with_code(MEMBER_NOT_FOUND_CODE)
}

account_command! {
    /// 角色是具名选项：角色与用户名都是自由字符串，位置参数换序时旧脚本会被静默解析成另一组参数。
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
    }
}

impl Command for MemberAdd {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        check_tenant_id(&self.tenant)?;
        check_names(&[self.role.as_str()])?;
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
        let accounts = accounts(ctx)?;
        let admin = accounts.admin()?;
        admin.require_tenant(&self.tenant).await?;
        let before = admin.role(user.id, &self.tenant).await?;
        if before.is_none() {
            admin.add_member(user.id, &self.tenant, &self.role).await?;
        }
        // 输出回读到的角色：已有成员与并发的另一条命令都可能让它不是这次请求的那个。
        let role = admin
            .role(user.id, &self.tenant)
            .await?
            .ok_or_else(|| not_a_member(&user.username, &self.tenant))?;
        if role != self.role {
            return Err(AppErr::conflict(format!(
                "user {} is already a member of tenant {} with role {role}; nothing was changed, run `fly member update {} --id {} --role {} --manager-role <ROLE>` to change the role",
                user.username, self.tenant, self.tenant, user.id, self.role
            ))
            .with_code(ROLE_MISMATCH_CODE));
        }
        Ok(Record::new()
            .field("user", user.id)
            .field("tenant", self.tenant)
            .field("role", role)
            .field("added", before.is_none())
            .into())
    }
}

/// 改动会让租户里不再有管理者角色的成员时 `AppErr` 的 code。
const LAST_MANAGER_CODE: &str = "fly_last_manager_conflict";

/// 命令不知道应用的 `TenantRoles`：管理者角色由 `--manager-role` 写明，有意清空管理员时写 `--allow-no-manager`，两者必给其一。
async fn change(
    ctx: &AppCtx,
    user: &AccountRecord,
    tenant: &str,
    change: MemberChange<'_>,
    (managers, allow_no_manager): (&[String], bool),
) -> Result<(), AppErr> {
    let roles: Vec<&str> = match allow_no_manager {
        true => Vec::new(),
        false => managers.iter().map(String::as_str).collect(),
    };
    let accounts = accounts(ctx)?;
    let admin = accounts.admin()?;
    match admin.change_member(user.id, tenant, change, &roles).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(AppErr::conflict(format!(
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
        about = "Change the role of a tenant member; the new role applies at the account's next check, and a change that would leave the tenant without a --manager-role holder is refused"
    )]
    struct MemberUpdate {
        #[arg(help = "Tenant id")]
        tenant: String,
        #[arg(long, value_name = "ROLE", help = "New member role")]
        role: String,
        #[arg(long = "manager-role", value_name = "ROLE", required_unless = "allow_no_manager", help = "A role that manages the tenant, repeated for each one; the tenant keeps at least one member holding one of them")]
        manager_roles: Vec<String>,
        #[arg(conflicts_with = "manager_roles", help = "Apply the change even when it leaves the tenant without a manager")]
        allow_no_manager: bool,
    }
}

impl Command for MemberUpdate {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        check_names(&[self.role.as_str()])?;
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
        let accounts = accounts(ctx)?;
        let before = accounts
            .admin()?
            .role(user.id, &self.tenant)
            .await?
            .ok_or_else(|| not_a_member(&user.username, &self.tenant))?;
        let updated = before != self.role;
        if updated {
            let role = MemberChange::Role(&self.role);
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
        about = "Remove an account from a tenant; its sessions under that tenant end at their next check, and a removal that would leave the tenant without a --manager-role holder is refused"
    )]
    struct MemberRemove {
        #[arg(help = "Tenant id")]
        tenant: String,
        #[arg(long = "manager-role", value_name = "ROLE", required_unless = "allow_no_manager", help = "A role that manages the tenant, repeated for each one; the tenant keeps at least one member holding one of them")]
        manager_roles: Vec<String>,
        #[arg(conflicts_with = "manager_roles", help = "Remove the member even when it leaves the tenant without a manager")]
        allow_no_manager: bool,
    }
}

impl Command for MemberRemove {
    /// 写错的用户名、写错的租户 id 与本来就不是成员的账户，都在确认提示之前以 404 结束。
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
        let accounts = accounts(ctx)?;
        let role = accounts.admin()?.role(user.id, &self.tenant).await?;
        role.map(drop)
            .ok_or_else(|| not_a_member(&user.username, &self.tenant))
    }

    async fn target(&mut self, ctx: &AppCtx) -> Result<Option<String>, AppErr> {
        account_target(ctx, self.username.as_deref(), &mut self.id).await
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let user = require_user(ctx, self.username.as_deref(), self.id).await?;
        // `check` 之后成员关系可能已被另一条命令移除：这时报不是成员，不报 `removed`。
        let guard = (self.manager_roles.as_slice(), self.allow_no_manager);
        change(ctx, &user, &self.tenant, MemberChange::Remove, guard).await?;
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
        let admin = accounts.admin()?;
        admin.require_tenant(&self.tenant).await?;
        let read = admin.list_members(&self.tenant, self.after, self.limit as u64 + 1);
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
            .admin()?
            .role(user.id, &self.tenant)
            .await?
            .ok_or_else(|| not_a_member(&user.username, &self.tenant))?;
        Ok(Record::new()
            .field("user", user.id)
            .field("tenant", self.tenant)
            .field("role", role)
            .into())
    }
}
