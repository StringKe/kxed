//! 成员页与账户页的「谁能打开、能授予什么」：租户角色是类型上的常量，表单与动作弹窗是静态声明，选项要在编译期就确定。

use std::sync::Arc;

/// 租户里的一个成员角色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TenantRole {
    name: &'static str,
    manager: bool,
}

impl TenantRole {
    /// 不管理成员的角色，例如 `member`。
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            manager: false,
        }
    }

    /// 能打开成员页、加入与移出成员、改角色的角色，例如 `admin`。
    pub const fn manager(name: &'static str) -> Self {
        Self {
            name,
            manager: true,
        }
    }

    pub const fn name(&self) -> &'static str {
        self.name
    }

    pub const fn is_manager(&self) -> bool {
        self.manager
    }
}

/// 应用的租户角色，按权限从高到低排列。管理者只能授予不高于自己的角色，也只能改动、移出角色不高于自己的成员；
/// 后台不会把租户里最后一个管理者降级或移出。运维角色不要写进这里，也不要与这里的角色同名。
///
/// ```
/// use kxed_livecell_fly::account::{TenantRole, TenantRoles};
///
/// struct Roles;
///
/// impl TenantRoles for Roles {
///     const ROLES: &'static [TenantRole] = &[TenantRole::manager("admin"), TenantRole::new("member")];
/// }
/// ```
pub trait TenantRoles: Send + Sync + 'static {
    const ROLES: &'static [TenantRole];
}

/// 角色在 `R::ROLES` 里的位置，越小越高；不在清单里的旧角色排在最后，任何管理者都能改动它。
pub(super) fn rank<R: TenantRoles>(role: &str) -> usize {
    R::ROLES
        .iter()
        .position(|known| known.name == role)
        .unwrap_or(usize::MAX)
}

pub(super) fn is_manager<R: TenantRoles>(role: &str) -> bool {
    R::ROLES
        .iter()
        .any(|known| known.manager && known.name == role)
}

pub(super) fn managers<R: TenantRoles>() -> Vec<&'static str> {
    R::ROLES
        .iter()
        .filter(|role| role.manager)
        .map(|role| role.name)
        .collect()
}

/// 全站账户页的开放范围：当前租户是 `tenant`，且在其中的角色属于 `roles`。两项都是具名字段，写反或漏写编译不过。
///
/// ```
/// use kxed_livecell_fly::account::Operators;
///
/// let operators = Operators { tenant: "ops", roles: &["operator"] };
/// assert_eq!(operators.tenant, "ops");
/// ```
#[derive(Clone, Copy, Debug)]
pub struct Operators<'a> {
    pub tenant: &'a str,
    pub roles: &'a [&'a str],
}

/// 构造时复制一份，Resource 克隆后共享。
#[derive(Debug)]
pub(super) struct OperatorScope {
    pub tenant: String,
    pub roles: Vec<String>,
}

impl OperatorScope {
    pub(super) fn shared(operators: Operators<'_>) -> Arc<Self> {
        Arc::new(Self {
            tenant: operators.tenant.to_owned(),
            roles: operators
                .roles
                .iter()
                .map(|role| (*role).to_owned())
                .collect(),
        })
    }
}
