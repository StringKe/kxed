//! 业务租户的角色，按权限从高到低：订单规则按 `admin` 与 `member` 判定，成员页从这份清单里给出角色选项与授予上限，页面上显示 `i18n` 目录里的角色名。
//! 运维租户的 `operator` 不在这里，租户管理员在成员页授予不了它。

use kxed::plugins::livecell::fly::account::{TenantRole, TenantRoles};
use kxed::plugins::livecell::Text;

pub struct Roles;

impl TenantRoles for Roles {
    const ROLES: &'static [TenantRole] = &[
        TenantRole::manager("admin").label(Text::msg("role-admin")),
        TenantRole::new("member").label(Text::msg("role-member")),
    ];
}

/// 全站用户管理页只给运维租户里的这个角色。
pub const OPERATOR: &str = "operator";
