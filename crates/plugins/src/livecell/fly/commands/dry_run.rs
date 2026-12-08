//! Fly 成员变更命令的 `--dry-run` 只读校验与预演输出。

use crate::livecell::fly::account_error::LAST_MANAGER_CODE;
use crate::livecell::fly::FlyAccounts;
use kxed_core::command::{usage_error, Output, Record};
use kxed_core::{AppErr, StatusCode};
use kxed_livecell::fly::account::AccountRecord;

pub(super) const ROLE_CONFLICT_CODE: &str = "fly_role_conflict";

/// 解析此次成员变更适用的管理员角色列表（与实际变更使用同一套 `with_roles` / `--manager-role` / `--allow-no-manager` 规则）。
pub(super) fn resolve_managers<'a>(
    accounts: &'a FlyAccounts,
    overrides: &'a [String],
    allow_no_manager: bool,
) -> Result<Vec<&'a str>, AppErr> {
    match (allow_no_manager, overrides.is_empty()) {
        (true, _) => Ok(Vec::new()),
        (false, false) => Ok(overrides.iter().map(String::as_str).collect()),
        (false, true) => accounts.manager_roles().map(<[_]>::to_vec).ok_or_else(|| {
            usage_error("the application registers no TenantRoles (with_roles::<R>() on FlyAccounts or on FlyAccountPlugin::seaorm(..)/database(..)); pass --manager-role <ROLE> or --allow-no-manager")
        }),
    }
}

pub(super) fn preview_member_add(
    user: &AccountRecord,
    tenant: String,
    role: String,
    before: Option<String>,
) -> Result<Output, AppErr> {
    let would_add = match before {
        Some(existing) if existing != role => {
            return Err(AppErr::conflict(format!(
                "user {} is already a member of tenant {} with role {existing}; nothing was changed, run `fly member update {} --id {} --role {}` to change the role",
                user.username, tenant, tenant, user.id, role
            ))
            .with_code(ROLE_CONFLICT_CODE));
        }
        Some(_) => false,
        None => true,
    };
    Ok(Record::new()
        .field("dry_run", true)
        .field("action", "would_add_member")
        .field("user", user.id)
        .field("tenant", tenant)
        .field("role", role)
        .field("would_add", would_add)
        .note("dry-run: membership was not modified")
        .into())
}

pub(super) async fn preview_member_update(
    accounts: &FlyAccounts,
    user: &AccountRecord,
    tenant: String,
    before: String,
    role: String,
    (overrides, allow_no_manager): (&[String], bool),
) -> Result<Output, AppErr> {
    let updated = before != role;
    if updated {
        let managers = resolve_managers(accounts, overrides, allow_no_manager)?;
        check_last_manager_dry_run(accounts, user, &tenant, &before, Some(&role), &managers)
            .await?;
    }
    Ok(Record::new()
        .field("dry_run", true)
        .field("action", "would_update_member")
        .field("user", user.id)
        .field("tenant", tenant)
        .field("previous_role", before)
        .field("role", role)
        .field("would_update", updated)
        .note("dry-run: membership was not modified")
        .into())
}

pub(super) async fn preview_member_remove(
    accounts: &FlyAccounts,
    user: &AccountRecord,
    tenant: String,
    before: String,
    (overrides, allow_no_manager): (&[String], bool),
) -> Result<Output, AppErr> {
    let managers = resolve_managers(accounts, overrides, allow_no_manager)?;
    check_last_manager_dry_run(accounts, user, &tenant, &before, None, &managers).await?;
    Ok(Record::new()
        .field("dry_run", true)
        .field("action", "would_remove_member")
        .field("user", user.id)
        .field("tenant", tenant)
        .field("role", before)
        .note("dry-run: membership was not removed")
        .into())
}

/// 在 `--dry-run` 路径中只读复核是否会移除或降级租户的最后一名管理员，提前返回与真实执行一致的 409 `fly_last_manager_conflict`。
async fn check_last_manager_dry_run(
    accounts: &FlyAccounts,
    user: &AccountRecord,
    tenant: &str,
    current_role: &str,
    new_role: Option<&str>,
    managers: &[&str],
) -> Result<(), AppErr> {
    if managers.is_empty() || !managers.contains(&current_role) {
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
            user.username,
            managers.join(" or ")
        ),
    )
    .with_code(LAST_MANAGER_CODE))
}
