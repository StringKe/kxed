//! 成员页与用户管理页的「谁能打开、能授予什么」：租户角色是类型上的常量，表单与动作弹窗是静态声明，选项要在编译期就确定。

use crate::account::{guard, is_valid_account_name, is_valid_tenant_id};
use crate::i18n::text;
use kxed_livecell_sdui::PageLanguage;
use std::fmt;
use std::sync::Arc;

/// 租户里的一个成员角色。`name` 是存进成员表的标识，页面上显示 `label_key` 指向的应用文案，没给时显示 `name`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TenantRole {
    name: &'static str,
    manager: bool,
    label_key: Option<&'static str>,
}

impl TenantRole {
    /// 不管理成员的角色，例如 `member`。
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            manager: false,
            label_key: None,
        }
    }

    /// 能打开成员页、加入与移出成员、改角色的管理员角色，例如 `admin`。
    pub const fn manager(name: &'static str) -> Self {
        Self {
            name,
            manager: true,
            label_key: None,
        }
    }

    /// 页面上的角色名取应用目录里的这个 key，按页面语言解析，与 `MESSAGES.label(key)` 同一份目录。参数是 key 不是文案，
    /// 所以带 `_key` 后缀：Fly 收 `&str` 的 `label` 一律是字面文案。
    pub const fn label_key(mut self, key: &'static str) -> Self {
        self.label_key = Some(key);
        self
    }

    pub const fn name(&self) -> &'static str {
        self.name
    }

    pub const fn is_manager(&self) -> bool {
        self.manager
    }
}

/// 应用的租户角色，按权限从高到低排列，至少有一个 [`TenantRole::manager`]。管理员只能授予不高于自己的角色，也只能改动、移出角色不高于自己的成员；
/// 后台不会把租户里最后一个管理员降级或移出。运维角色不写进这里，与这里的角色同名时用户管理页构造失败。
///
/// ```
/// use kxed_livecell_fly::account::{TenantRole, TenantRoles};
///
/// struct Roles;
///
/// impl TenantRoles for Roles {
///     const ROLES: &'static [TenantRole] = &[
///         TenantRole::manager("admin").label_key("role-admin"),
///         TenantRole::new("member").label_key("role-member"),
///     ];
/// }
///
/// assert_eq!(Roles::managers(), ["admin"]);
/// ```
pub trait TenantRoles: Send + Sync + 'static {
    const ROLES: &'static [TenantRole];

    /// 管理员角色的名字，按 `ROLES` 的顺序；交给 `ManagerGuard::keep` 保住租户里的管理员。
    fn managers() -> Vec<&'static str>
    where
        Self: Sized,
    {
        Self::ROLES
            .iter()
            .filter(|role| role.manager)
            .map(|role| role.name)
            .collect()
    }
}

/// 页面上的角色名：声明了 `label_key` 时按页面语言取应用文案，清单外的旧角色与没声明的显示存下的名字。
pub(super) fn display<R: TenantRoles>(page: &impl PageLanguage, role: &str) -> String {
    let label = R::ROLES.iter().find(|known| known.name == role);
    match label.and_then(|known| known.label_key) {
        Some(key) => text(page, key, &[]),
        None => role.to_owned(),
    }
}

/// 与事务里的 `ManagerGuard::check` 同一个排位。
pub(super) fn rank<R: TenantRoles>(role: &str) -> usize {
    guard::rank(R::ROLES, role)
}

pub(super) fn is_manager<R: TenantRoles>(role: &str) -> bool {
    guard::is_manager(R::ROLES, role)
}

/// 用户管理页的开放范围：当前租户是 `tenant`，且在其中的角色属于 `roles`。两项都是具名字段，写反或漏写编译不过；
/// `roles` 里的运维角色彼此平级，都能重置、清除两步验证或删除任何账户（含其他运维）。
///
/// ```
/// use kxed_livecell_fly::account::{Operators, OperatorsError, TenantRole};
///
/// let operators = Operators { tenant: "ops", roles: &["operator"] };
/// let roles = [TenantRole::manager("admin"), TenantRole::new("member")];
/// assert_eq!(operators.check(&roles), Ok(()));
/// let clash = Operators { tenant: "ops", roles: &["admin"] };
/// assert_eq!(clash.check(&roles), Err(OperatorsError::TenantRole("admin".into())));
/// ```
#[derive(Clone, Copy, Debug)]
pub struct Operators<'a> {
    pub tenant: &'a str,
    pub roles: &'a [&'a str],
}

impl Operators<'_> {
    /// 按应用的租户角色核对：`roles` 为空、名字不合账户名规则或与 `tenant_roles` 里的角色同名时返回 [`OperatorsError`]。
    /// [`super::UsersResource::new`] 与宿主的 `config check` 都用它，同一份 `Operators` 两处结论相同。
    pub fn check(&self, tenant_roles: &[TenantRole]) -> Result<(), OperatorsError> {
        if self.roles.is_empty() {
            return Err(OperatorsError::NoRoles);
        }
        if !is_valid_tenant_id(self.tenant) {
            return Err(OperatorsError::InvalidName(self.tenant.to_owned()));
        }
        for role in self.roles {
            if !is_valid_account_name(role) {
                return Err(OperatorsError::InvalidName((*role).to_owned()));
            }
            if tenant_roles.iter().any(|known| known.name == *role) {
                return Err(OperatorsError::TenantRole((*role).to_owned()));
            }
        }
        Ok(())
    }
}

/// `Operators` 不能用：用户管理页没有建出来。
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
        operators.check(R::ROLES)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_livecell_sdui::{Locale, RenderCtx};

    struct Labeled;

    impl TenantRoles for Labeled {
        const ROLES: &'static [TenantRole] = &[
            TenantRole::manager("admin").label_key("role-admin"),
            TenantRole::new("member"),
        ];
    }

    /// 声明了 label_key 的角色按页面语言取应用文案；没声明的与清单外的旧角色显示存下的名字。
    #[test]
    fn roles_show_their_application_label() {
        let app = crate::i18n::catalog_builder()
            .unwrap()
            .override_sources(&[
                ("zh-CN", "role-admin = 管理员"),
                ("en", "role-admin = Administrator"),
            ])
            .unwrap()
            .build();
        let (zh, en) = (Locale::parse("zh-CN").unwrap(), Locale::en());
        let chinese = RenderCtx::new("p", 0).with_locale(&zh, Some(&app));
        let english = RenderCtx::new("p", 0).with_locale(&en, Some(&app));
        assert_eq!(display::<Labeled>(&chinese, "admin"), "管理员");
        assert_eq!(display::<Labeled>(&english, "admin"), "Administrator");
        assert_eq!(display::<Labeled>(&chinese, "member"), "member");
        assert_eq!(display::<Labeled>(&chinese, "legacy"), "legacy");
        assert_eq!(Labeled::managers(), ["admin"]);
    }
}
