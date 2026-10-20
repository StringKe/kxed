//! 改角色与移出的守卫：保住租户里的管理员，内置成员页另带上调用者。规则写在 [`ManagerGuard::check`] 一处，
//! 参考实现与自己实现 `AccountAdmin` 的 service 在同一个事务里锁住行之后都调它，结论不随实现而变。

use super::{AccountError, TenantRole};

/// [`super::AccountAdmin::update_member`] 与 [`super::AccountAdmin::remove_member`] 怎样保住租户里的管理员，
/// 与 `fly member` 命令的缺省、`--manager-role` 和 `--allow-no-manager` 一一对应；handler 里用 `FlyAccounts::manager_guard()` 取登记的那一份。
///
/// ```
/// use kxed_livecell_fly::account::{ManagerGuard, TenantRole};
///
/// assert!(ManagerGuard::keep(&[]).is_none());
/// let roles = [TenantRole::manager("admin"), TenantRole::new("member")];
/// let guard = ManagerGuard::keep(&["admin"]).unwrap().acting_as(7, &roles);
/// assert_eq!(guard.managers(), ["admin"]);
/// assert_eq!(guard.actor(), Some(7));
/// assert!(ManagerGuard::ALLOW_NONE.managers().is_empty());
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ManagerGuard<'a> {
    managers: &'a [&'a str],
    actor: Option<Actor<'a>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Actor<'a> {
    user: i64,
    roles: &'a [TenantRole],
}

/// 实现方在事务里锁住行之后读到的事实，交给 [`ManagerGuard::check`]。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LockedMembers<'a> {
    /// 目标成员现在的角色。
    pub target: &'a str,
    /// 目标之外还有角色在 [`ManagerGuard::managers`] 里的成员。
    pub other_manager: bool,
    /// [`ManagerGuard::actor`] 现在在这个租户里的角色，不是成员时为 `None`；守卫没带调用者时不读。
    pub actor: Option<&'a str>,
}

impl<'a> ManagerGuard<'a> {
    /// 有意允许租户里不再有管理员，只用于运维操作。
    pub const ALLOW_NONE: Self = Self {
        managers: &[],
        actor: None,
    };

    /// 这次改动会让清单里角色的最后一个成员失去这种角色时拒绝，返回 `LastManager`。清单为空时返回 `None`：
    /// 空清单什么都保不住，有意清空写 [`Self::ALLOW_NONE`]。
    pub fn keep(managers: &'a [&'a str]) -> Option<Self> {
        (!managers.is_empty()).then_some(Self {
            managers,
            actor: None,
        })
    }

    /// 带上调用者 `user` 与应用的租户角色 `roles`（按权限从高到低）：调用者此刻要是 `roles` 里的管理员，
    /// 不能改自己，目标的现有角色与新角色都不能高于他，否则返回 `Denied`。
    pub fn acting_as(self, user: i64, roles: &'a [TenantRole]) -> Self {
        Self {
            actor: Some(Actor { user, roles }),
            ..self
        }
    }

    /// 要在事务里锁住并核对的管理员角色，[`Self::ALLOW_NONE`] 时为空。
    pub fn managers(&self) -> &'a [&'a str] {
        self.managers
    }

    /// 带了调用者时是他的账户 id，实现方连同目标行一起锁住它的成员行。
    pub fn actor(&self) -> Option<i64> {
        self.actor.map(|actor| actor.user)
    }

    /// 改动账户 `user` 前的判定，`role` 为新角色，`None` 是移出；不放行时什么都不要写。
    pub fn check(
        &self,
        user: i64,
        role: Option<&str>,
        locked: LockedMembers<'_>,
    ) -> Result<(), AccountError> {
        if let Some(actor) = self.actor {
            let rank = |role: &str| rank(actor.roles, role);
            let caller = locked
                .actor
                .filter(|role| is_manager(actor.roles, role))
                .map(rank);
            let allowed = caller.is_some_and(|caller| {
                actor.user != user
                    && rank(locked.target) >= caller
                    && role.is_none_or(|role| rank(role) >= caller)
            });
            if !allowed {
                return Err(AccountError::Denied);
            }
        }
        let manages = |role: &str| self.managers.contains(&role);
        if manages(locked.target) && !locked.other_manager && !role.is_some_and(manages) {
            return Err(AccountError::LastManager);
        }
        Ok(())
    }
}

/// 角色在 `roles` 里的位置，越小越高；不在清单里的旧角色排在最后，任何管理员都能改动它。
pub(super) fn rank(roles: &[TenantRole], role: &str) -> usize {
    roles
        .iter()
        .position(|known| known.name() == role)
        .unwrap_or(usize::MAX)
}

pub(super) fn is_manager(roles: &[TenantRole], role: &str) -> bool {
    roles
        .iter()
        .any(|known| known.is_manager() && known.name() == role)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLES: &[TenantRole] = &[
        TenantRole::manager("owner"),
        TenantRole::manager("admin"),
        TenantRole::new("member"),
    ];

    fn locked<'a>(target: &'a str, other: bool, actor: Option<&'a str>) -> LockedMembers<'a> {
        LockedMembers {
            target,
            other_manager: other,
            actor,
        }
    }

    #[test]
    fn keeping_managers_refuses_only_the_last_one() {
        let keep = ManagerGuard::keep(&["owner", "admin"]).unwrap();
        let last = locked("admin", false, None);
        assert_eq!(
            keep.check(2, Some("member"), last),
            Err(AccountError::LastManager)
        );
        assert_eq!(keep.check(2, None, last), Err(AccountError::LastManager));
        assert_eq!(keep.check(2, Some("owner"), last), Ok(()));
        assert_eq!(keep.check(2, None, locked("admin", true, None)), Ok(()));
        assert_eq!(keep.check(2, None, locked("member", false, None)), Ok(()));
        let none = ManagerGuard::ALLOW_NONE;
        assert_eq!(none.check(2, None, last), Ok(()));
    }

    #[test]
    fn an_empty_list_is_not_a_guard() {
        assert_eq!(ManagerGuard::keep(&[]), None);
        assert_eq!(ManagerGuard::ALLOW_NONE.actor(), None);
    }

    /// 调用者的角色在事务里读出：已被降级、目标或新角色高于他、改的是自己，都不写。
    #[test]
    fn the_caller_is_checked_against_the_locked_rows() {
        let guard = ManagerGuard::keep(&["owner", "admin"])
            .unwrap()
            .acting_as(1, ROLES);
        let admin = Some("admin");
        assert_eq!(
            guard.check(2, Some("member"), locked("member", true, admin)),
            Ok(())
        );
        assert_eq!(
            guard.check(2, Some("admin"), locked("legacy", true, admin)),
            Ok(())
        );
        let denied = Err(AccountError::Denied);
        assert_eq!(
            guard.check(2, None, locked("member", true, Some("member"))),
            denied
        );
        assert_eq!(guard.check(2, None, locked("member", true, None)), denied);
        assert_eq!(guard.check(2, None, locked("owner", true, admin)), denied);
        assert_eq!(
            guard.check(2, Some("owner"), locked("member", true, admin)),
            denied
        );
        assert_eq!(
            guard.check(1, Some("member"), locked("admin", true, admin)),
            denied
        );
    }
}
