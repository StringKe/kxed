//! `FlyAdmin` 写入前的判定：角色要是 `with_roles` 登记的，经 `FlyAccounts::admin_for` 带了调用者时另按内置页面的上限判定。
//! 加入按读到的调用者角色判定，改角色与移出由 `ManagerGuard` 在写入的事务里判定，成员关系以外的写入要调用者是 `with_operators` 登记的运维。

use super::FlyAdmin;
use crate::fly::session::ROLES_NOT_REGISTERED_CODE;
use kxed_core::AppErr;
use kxed_livecell_fly::account::{AccountError, ManagerGuard};

/// 登记了 `with_roles` 而角色不在其中时的 code。
const INVALID_ROLE_CODE: &str = "fly_invalid_role";

impl<'a> FlyAdmin<'a> {
    /// 与 `fly member` 命令的 `--role` 同一份清单：写错大小写不会静默生成一个没有权限的角色；没有登记时不限。
    pub(super) fn check_role(&self, tenant: &str, role: &str) -> Result<(), AppErr> {
        let accounts = self.accounts;
        let choices = accounts.and_then(|accounts| accounts.role_choices_rejecting(tenant, role));
        let Some(allowed) = choices else {
            return Ok(());
        };
        Err(AppErr::unprocessable(format!(
            "role {role} is not a role registered for tenant {tenant}; choose one of: {}",
            allowed.join(", ")
        ))
        .with_code(INVALID_ROLE_CODE))
    }

    /// 改角色与移出用的守卫：`with_guard` 给的那一份，否则是登记的管理员角色；带了调用者时再接上他与登记的角色，
    /// `tenant` 是运维租户时另接上登记的运维范围：不在登记角色里的角色（运维角色与旧角色）只有运维能授予或撤销。
    pub(super) fn member_guard(&self, tenant: &str) -> Result<ManagerGuard<'a>, AppErr> {
        let guard = match (self.guard, self.accounts) {
            (Some(guard), _) => guard,
            (None, Some(accounts)) => accounts.manager_guard()?,
            (None, None) => {
                return Err(AppErr::wiring("FlyAdmin::from(AccountAdminRef) reads no registered TenantRoles; give the guard with with_guard(ManagerGuard::keep(&managers))")
                    .with_code(ROLES_NOT_REGISTERED_CODE));
            }
        };
        let roles = self
            .accounts
            .and_then(|accounts| accounts.registered_roles());
        let Some((actor, roles)) = self.actor.zip(roles) else {
            return Ok(guard);
        };
        let operators = self
            .accounts
            .and_then(|accounts| accounts.registered_operators())
            .filter(|operators| operators.tenant == tenant);
        let guard = guard.with_actor(actor, roles);
        Ok(match operators {
            Some(operators) => guard.with_operators(operators),
            None => guard,
        })
    }

    /// 加入成员时调用者此刻要是这个租户的管理员，`role` 不高于他的角色，运维角色要他本身是运维；与成员页一样按读数判定，不在写入的事务里复核。
    pub(super) async fn check_grant(&self, tenant: &str, role: &str) -> Result<(), AppErr> {
        let Some(actor) = self.actor else {
            return Ok(());
        };
        let actor_role = self.find_role(actor, tenant).await?;
        let checked = self
            .member_guard(tenant)?
            .check_grant(role, actor_role.as_deref());
        checked.map_err(|error| self.failure(error))
    }

    /// 开户、建租户、停用、改密码、删号与两步验证这些全站写入与用户管理页同一个开放范围：调用者此刻在 `with_operators` 登记的运维租户里、
    /// 角色是运维角色；没有登记时谁都不是运维。没带调用者（`admin()`、命令与 Seeder）时放行。
    pub(super) async fn check_operator(&self) -> Result<(), AppErr> {
        let Some(actor) = self.actor else {
            return Ok(());
        };
        let operators = self
            .accounts
            .and_then(|accounts| accounts.registered_operators());
        let Some(operators) = operators else {
            return Err(self.failure(AccountError::Denied));
        };
        let role = self.find_role(actor, &operators.tenant).await?;
        match role {
            Some(role) if operators.roles.contains(&role) => Ok(()),
            _ => Err(self.failure(AccountError::Denied)),
        }
    }
}
