//! 成员页与用户管理页的「谁能打开、能授予什么」：租户角色是类型上的常量，表单与动作弹窗是静态声明，选项要在编译期就确定。

use crate::fly::account::{guard, is_valid_account_name, is_valid_tenant_id, DEFAULT_TENANT};
use crate::fly::i18n;
use crate::sdui::{PageLanguage, Text};
use std::fmt;
use std::sync::Arc;

/// 租户里的一个成员角色。`name` 是存进成员表的标识，页面上显示 `label` 给出的文案，没给时显示 `name`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TenantRole {
    name: &'static str,
    manager: bool,
    label: Option<Text>,
}

impl TenantRole {
    /// 不管理成员的角色，例如 `member`。
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            manager: false,
            label: None,
        }
    }

    /// 能打开成员页、加入与移出成员、改角色的管理员角色，例如 `admin`。
    pub const fn manager(name: &'static str) -> Self {
        Self {
            name,
            manager: true,
            label: None,
        }
    }

    /// 页面上的角色名，与 Fly 页面其他标签同一种值：`Text::msg(key)` 按页面语言取应用目录里的文案，`Text::literal` 原样显示，运行期的字符串写 `.into()`。
    /// 只能设一次，第二次调用在 `const` 里是编译错误，运行期 panic。
    pub const fn label(mut self, label: Text) -> Self {
        assert!(self.label.is_none(), "TenantRole::label is set once");
        // const fn 不能析构带 drop glue 的值；上一行保证被丢弃的只会是 `None`。
        std::mem::forget(self.label.replace(label));
        self
    }

    pub const fn name(&self) -> &'static str {
        self.name
    }

    pub const fn is_manager(&self) -> bool {
        self.manager
    }

    /// [`Self::label`] 登记的文案，没登记时为 `None`。
    pub const fn label_text(&self) -> Option<&Text> {
        self.label.as_ref()
    }
}

/// 应用的租户角色，按权限从高到低排列，至少有一个 [`TenantRole::manager`]。管理员只能授予不高于自己的角色，也只能改动、移出角色不高于自己的成员；
/// 后台不会把租户里最后一个管理员降级或移出。运维角色不写进这里，与这里的角色同名时用户管理页构造失败。
///
/// ```
/// use kxed_livecell::fly::account::{TenantRole, TenantRoles};
/// use kxed_livecell::sdui::Text;
///
/// struct Roles;
///
/// impl TenantRoles for Roles {
///     const ROLES: &'static [TenantRole] = &[
///         TenantRole::manager("admin").label(Text::msg("role-admin")),
///         TenantRole::new("member").label(Text::msg("role-member")),
///         TenantRole::new("guest").label(Text::literal("Guest")),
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

/// 页面上的角色名：给了 `label` 时按页面语言解析，清单外的角色与没给的显示存下的名字。
pub(super) fn display<R: TenantRoles>(page: &impl PageLanguage, role: &str) -> String {
    let known = R::ROLES.iter().find(|known| known.name == role);
    match known.and_then(|known| known.label.as_ref()) {
        Some(label) => i18n::label(page, label),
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

/// 用户管理页的开放范围：当前租户是 `tenant`（单组织默认为 `"default"`），且在其中的角色属于 `roles`。
/// `roles` 里的运维角色彼此平级，都能重置、清除两步验证或删除任何账户（含其他运维）。租户与角色可以直接取自配置节的 `String` 与 `Vec<String>`。
///
/// ```
/// use kxed_livecell::fly::account::{Operators, OperatorsError, TenantRole};
///
/// let operators = Operators::new(["operator"]);
/// let roles = [TenantRole::manager("admin"), TenantRole::new("member")];
/// assert_eq!(operators.check(&roles), Ok(()));
/// let multi = Operators::in_tenant("ops", ["operator"]);
/// assert_eq!(multi.check(&roles), Ok(()));
/// let clash = Operators::new(["admin"]);
/// assert_eq!(clash.check(&roles), Err(OperatorsError::TenantRole("admin".into())));
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operators {
    pub tenant: String,
    pub roles: Vec<String>,
    /// 运维角色在页面上的称呼，由 [`Self::label`] 登记；没登记的角色显示存下的名字。
    pub labels: Vec<(String, Text)>,
}

impl Operators {
    /// 单组织默认构造：租户自动使用 `"default"`。
    pub fn new(roles: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::in_tenant(DEFAULT_TENANT, roles)
    }

    /// 多租户显式构造：指定运维所在租户与运维角色列表。
    pub fn in_tenant(
        tenant: impl Into<String>,
        roles: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            tenant: tenant.into(),
            roles: roles.into_iter().map(Into::into).collect(),
            labels: Vec::new(),
        }
    }

    /// 运维角色 `role` 在页面上的称呼，与 [`TenantRole::label`] 同一种值；顶栏账户菜单的菜单头据此显示角色。
    pub fn label(mut self, role: impl Into<String>, label: Text) -> Self {
        self.labels.push((role.into(), label));
        self
    }

    pub fn role_label(&self, role: &str) -> Option<&Text> {
        self.labels
            .iter()
            .find(|(name, _)| name == role)
            .map(|(_, label)| label)
    }

    /// 按应用的租户角色核对：`roles` 为空、名字不合账户名规则或与 `tenant_roles` 里的角色同名时返回 [`OperatorsError`]。
    /// [`super::UsersResource::new`] 与宿主的 `config check` 都用它，同一份 `Operators` 两处结论相同。
    pub fn check(&self, tenant_roles: &[TenantRole]) -> Result<(), OperatorsError> {
        if self.roles.is_empty() {
            return Err(OperatorsError::NoRoles);
        }
        if !is_valid_tenant_id(&self.tenant) {
            return Err(OperatorsError::InvalidName(self.tenant.clone()));
        }
        for role in &self.roles {
            if !is_valid_account_name(role) {
                return Err(OperatorsError::InvalidName(role.clone()));
            }
            if tenant_roles.iter().any(|known| known.name == role.as_str()) {
                return Err(OperatorsError::TenantRole(role.clone()));
            }
        }
        Ok(())
    }

    /// 核对后共享一份，Resource 克隆直接复用。
    pub(super) fn shared<R: TenantRoles>(self) -> Result<Arc<Self>, OperatorsError> {
        self.check(R::ROLES)?;
        Ok(Arc::new(self))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdui::{Locale, RenderCtx};

    struct Labeled;

    impl TenantRoles for Labeled {
        const ROLES: &'static [TenantRole] = &[
            TenantRole::manager("admin").label(Text::msg("role-admin")),
            TenantRole::new("owner").label(Text::literal("Owner")),
            TenantRole::new("member"),
        ];
    }

    /// 运行期拼出的文案同样只设一次：第二次设置 panic，第一次的值不会被静默丢掉。
    #[test]
    #[should_panic(expected = "TenantRole::label is set once")]
    fn a_label_is_set_once() {
        let named = TenantRole::new("owner").label(String::from("Owner 1").into());
        assert_eq!(named.label, Some(Text::literal("Owner 1")));
        let _ = named.label(Text::literal("Owner"));
    }

    /// 目录 key 按页面语言取应用文案，字面文案原样显示；没给的与清单外的角色显示存下的名字。
    #[test]
    fn roles_show_their_application_label() {
        let app = crate::fly::i18n::catalog_builder()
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
        assert_eq!(display::<Labeled>(&chinese, "owner"), "Owner");
        assert_eq!(display::<Labeled>(&chinese, "member"), "member");
        assert_eq!(display::<Labeled>(&chinese, "legacy"), "legacy");
        assert_eq!(Labeled::managers(), ["admin"]);
    }
}
