//! 成员页与用户管理页的「谁能打开、能授予什么」：租户角色是类型上的常量，表单与动作弹窗是静态声明，选项要在编译期就确定。

use crate::account::{is_valid_account_name, is_valid_tenant_id};
use std::fmt;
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
/// 后台不会把租户里最后一个管理者降级或移出。运维角色不写进这里，与这里的角色同名时用户管理页构造失败。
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

/// 用户管理页的开放范围：当前租户是 `tenant`，且在其中的角色属于 `roles`。两项都是具名字段，写反或漏写编译不过；
/// `roles` 为空、名字不合账户名规则或与 `TenantRoles` 里的角色同名时，[`super::UsersResource::new`] 返回 [`OperatorsError`]。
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

/// `Operators` 不能用：用户管理页没有建出来，`with_panels` 回调以它结束，启动失败。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OperatorsError {
    /// `roles` 为空，页面会对所有人隐藏。
    NoRoles,
    /// 租户 id 或这个角色名不合账户名规则，库里不会有这样的成员。
    InvalidName(String),
    /// 运维角色与 `TenantRoles` 里的这个角色同名：任何业务租户的管理员都能在成员页授予它。
    TenantRole(String),
}

impl fmt::Display for OperatorsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRoles => write!(f, "Operators.roles is empty; the users page would open for nobody"),
            Self::InvalidName(name) => write!(f, "Operators names `{name}`, which is not a valid tenant id or role"),
            Self::TenantRole(role) => write!(f, "operator role `{role}` is also a TenantRoles role; any tenant manager could grant it on the members page"),
        }
    }
}

impl std::error::Error for OperatorsError {}

/// 构造时复制一份，Resource 克隆后共享。
#[derive(Debug)]
pub(super) struct OperatorScope {
    pub tenant: String,
    pub roles: Vec<String>,
}

impl OperatorScope {
    pub(super) fn shared<R: TenantRoles>(
        operators: Operators<'_>,
    ) -> Result<Arc<Self>, OperatorsError> {
        if operators.roles.is_empty() {
            return Err(OperatorsError::NoRoles);
        }
        if !is_valid_tenant_id(operators.tenant) {
            return Err(OperatorsError::InvalidName(operators.tenant.to_owned()));
        }
        for role in operators.roles {
            if !is_valid_account_name(role) {
                return Err(OperatorsError::InvalidName((*role).to_owned()));
            }
            if R::ROLES.iter().any(|known| known.name == *role) {
                return Err(OperatorsError::TenantRole((*role).to_owned()));
            }
        }
        Ok(Arc::new(Self {
            tenant: operators.tenant.to_owned(),
            roles: operators
                .roles
                .iter()
                .map(|role| (*role).to_owned())
                .collect(),
        }))
    }
}
