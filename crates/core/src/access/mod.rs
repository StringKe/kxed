//! 按 guard 取得身份的角色与权限，对应 sa-token 的 `StpInterface`。

mod layer;
#[cfg(test)]
mod layer_tests;
mod policy;
mod registry;
mod revalidation;
#[cfg(test)]
mod tests;

pub use layer::{require_permission, require_role, RequireAccess, RequireAccessService};
/// App 组装用，应用经 `App::policy` 与 `App::gate_before` 登记，经 `ctx.authorize` 判定。
#[doc(hidden)]
pub use policy::PolicyRegistry;
pub use policy::{Decision, Policy};
pub use registry::{
    AccessDiagnosticError, AccessError, GuardAccess, GuardAccessRegistry, SharedGuardAccess,
};
pub use revalidation::{IdentityRevalidation, Initiator};

use crate::AppErr;
use std::collections::BTreeSet;
use std::sync::Arc;

pub const MAX_GRANTS: usize = 1_024;
pub const MAX_GRANT_BYTES: usize = 128;

/// 一个身份拥有的角色与权限。权限可以是 `*`（全部）或以 `.*` 结尾的前缀通配，角色只做精确匹配。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grants {
    roles: BTreeSet<Arc<str>>,
    permissions: BTreeSet<Arc<str>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GrantsError {
    Invalid,
    TooMany,
}

impl Grants {
    /// 角色与权限各至多 [`MAX_GRANTS`] 个，每个 1..=[`MAX_GRANT_BYTES`] bytes、不含空白与控制字符；权限的 `*` 只能单独出现
    /// 或作结尾的 `.*`，角色不能含 `*`。不符合时返回 `GrantsError`，在 `GuardAccess` 里 `?` 成 `AccessError::InvalidGrants`。
    pub fn new<R, P>(roles: R, permissions: P) -> Result<Self, GrantsError>
    where
        R: IntoIterator,
        R::Item: Into<Arc<str>>,
        P: IntoIterator,
        P::Item: Into<Arc<str>>,
    {
        let roles = collect(roles, |role| valid_name(role) && !role.contains('*'))?;
        let permissions = collect(permissions, valid_pattern)?;
        Ok(Self { roles, permissions })
    }

    /// 只有角色、没有权限，校验同 [`Grants::new`]。
    pub fn roles_only<R>(roles: R) -> Result<Self, GrantsError>
    where
        R: IntoIterator,
        R::Item: Into<Arc<str>>,
    {
        Self::new(roles, std::iter::empty::<Arc<str>>())
    }

    /// 只有权限、没有角色，校验同 [`Grants::new`]。
    pub fn permissions_only<P>(permissions: P) -> Result<Self, GrantsError>
    where
        P: IntoIterator,
        P::Item: Into<Arc<str>>,
    {
        Self::new(std::iter::empty::<Arc<str>>(), permissions)
    }

    pub fn roles(&self) -> impl Iterator<Item = &str> {
        self.roles.iter().map(AsRef::as_ref)
    }

    pub fn permissions(&self) -> impl Iterator<Item = &str> {
        self.permissions.iter().map(AsRef::as_ref)
    }

    pub fn has_role(&self, role: &str) -> bool {
        self.roles.contains(role)
    }

    pub fn has_permission(&self, permission: &str) -> bool {
        self.permissions
            .iter()
            .any(|grant| matches_permission(grant, permission))
    }

    /// 缺少角色时返回 403。
    pub fn require_role(&self, role: &str) -> Result<(), AppErr> {
        if self.has_role(role) {
            Ok(())
        } else {
            Err(forbidden())
        }
    }

    /// 缺少权限时返回 403。
    pub fn require_permission(&self, permission: &str) -> Result<(), AppErr> {
        if self.has_permission(permission) {
            Ok(())
        } else {
            Err(forbidden())
        }
    }
}

/// `grant` 为 `*` 时匹配全部；以 `.*` 结尾时匹配该前缀下至少再多一段的权限；其余精确匹配。
pub fn matches_permission(grant: &str, permission: &str) -> bool {
    if grant == "*" {
        return !permission.is_empty();
    }
    match grant.strip_suffix('*') {
        Some(prefix) => permission.len() > prefix.len() && permission.starts_with(prefix),
        None => grant == permission,
    }
}

fn collect<I>(items: I, valid: fn(&str) -> bool) -> Result<BTreeSet<Arc<str>>, GrantsError>
where
    I: IntoIterator,
    I::Item: Into<Arc<str>>,
{
    let mut set = BTreeSet::new();
    for item in items {
        let item = item.into();
        if !valid(&item) {
            return Err(GrantsError::Invalid);
        }
        set.insert(item);
        if set.len() > MAX_GRANTS {
            return Err(GrantsError::TooMany);
        }
    }
    Ok(set)
}

fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_GRANT_BYTES
        && !value
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
}

fn valid_pattern(value: &str) -> bool {
    if !valid_name(value) {
        return false;
    }
    match value.find('*') {
        None => true,
        Some(index) => index + 1 == value.len() && (value == "*" || value.ends_with(".*")),
    }
}

fn forbidden() -> AppErr {
    AppErr::forbidden()
}

impl std::fmt::Display for GrantsError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Invalid => {
                "grant names must be 1..=128 bytes without whitespace or misplaced wildcards"
            }
            Self::TooMany => "grants exceed 1024 roles or permissions",
        })
    }
}

impl std::error::Error for GrantsError {}
