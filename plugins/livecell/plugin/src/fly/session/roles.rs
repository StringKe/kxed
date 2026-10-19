//! 应用登记的租户角色与运维范围：`fly member` 命令据此保住租户里的管理员，`config check` 与 start 据此核对 `Operators`，
//! 用户管理页读同一份登记。

use super::FlyAccounts;
use kxed_livecell_fly::account::{Operators, TenantRole, TenantRoles};

impl FlyAccounts {
    /// 登记应用的租户角色。`fly member update` 与 `remove` 缺省保住其中的管理员角色，`--manager-role` 只在覆盖时写；
    /// 成员页与用户管理页用同一个 `R`。
    pub fn with_roles<R: TenantRoles>(mut self) -> Self {
        self.roles = Some(R::ROLES);
        self
    }

    /// 登记用户管理页的开放范围，`users_resource` 读这一份。`config check` 与 start 按 `with_roles` 登记的角色用
    /// `Operators::check` 核对，不能用时两处给出同一条配置错误。
    pub fn with_operators(mut self, operators: Operators<'static>) -> Self {
        self.operators = Some(operators);
        self
    }

    /// 登记的管理员角色；没有 `with_roles` 时为 `None`。
    pub(in crate::fly) fn manager_roles(&self) -> Option<Vec<&'static str>> {
        let roles = self.roles?.iter().filter(|role| role.is_manager());
        Some(roles.map(TenantRole::name).collect())
    }

    pub(in crate::fly) fn registered_roles(&self) -> Option<&'static [TenantRole]> {
        self.roles
    }

    pub(in crate::fly) fn registered_operators(&self) -> Option<Operators<'static>> {
        self.operators
    }

    /// 预检与 start 同一个判定；没有 `with_operators` 时不涉及用户管理页，什么都不查。
    pub(in crate::fly) fn check_operators(&self) -> Result<(), String> {
        let Some(operators) = self.operators else {
            return Ok(());
        };
        let Some(roles) = self.roles else {
            return Err("FlyAccounts::with_operators needs with_roles::<R>(): operator roles must not be tenant roles, and the check needs them".to_owned());
        };
        operators
            .check(roles)
            .map_err(|error| format!("Fly users page: {error}"))
    }
}
