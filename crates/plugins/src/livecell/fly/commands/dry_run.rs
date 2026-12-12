//! Fly 成员变更命令的 `--dry-run` 只读校验与预演输出。

use kxed_core::command::{Output, Record};
use kxed_core::AppErr;
use kxed_livecell::fly::account::AccountRecord;

pub(super) const ROLE_CONFLICT_CODE: &str = "fly_role_conflict";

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
                user.identifier, tenant, tenant, user.id, role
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

pub(super) fn preview_member_update(
    user: &AccountRecord,
    tenant: String,
    before: String,
    role: String,
) -> Output {
    let updated = before != role;
    Record::new()
        .field("dry_run", true)
        .field("action", "would_update_member")
        .field("user", user.id)
        .field("tenant", tenant)
        .field("previous_role", before)
        .field("role", role)
        .field("would_update", updated)
        .note("dry-run: membership was not modified")
        .into()
}

pub(super) fn preview_member_remove(
    user: &AccountRecord,
    tenant: String,
    before: String,
) -> Output {
    Record::new()
        .field("dry_run", true)
        .field("action", "would_remove_member")
        .field("user", user.id)
        .field("tenant", tenant)
        .field("role", before)
        .note("dry-run: membership was not removed")
        .into()
}
