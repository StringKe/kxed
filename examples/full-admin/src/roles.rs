//! 店铺租户的角色，按权限从高到低。成员页从这份清单里给出角色选项与授予上限。

use kxed::plugins::livecell::fly::account::{TenantRole, TenantRoles};
use kxed::plugins::livecell::Text;

pub const OWNER: &str = "owner";

pub struct Roles;

impl TenantRoles for Roles {
    const ROLES: &'static [TenantRole] = &[
        TenantRole::manager(OWNER).label(Text::literal("店长")),
        TenantRole::new("staff").label(Text::literal("店员")),
    ];
}
