//! 改角色与移出的守卫：保住租户里的管理员，内置成员页另带上调用者。规则写在 [`ManagerGuard::check`] 一处，
//! 参考实现与自己实现 `AccountAdmin` 的 service 在同一个事务里锁住行之后都调它，结论不随实现而变。

use super::{AccountError, FlyActor, Operators, TenantRole};

/// [`super::AccountAdmin::update_member`] 与 [`super::AccountAdmin::remove_member`] 怎样保住租户里的管理员，
/// 与 `fly member` 命令的缺省、`--manager-role` 和 `--allow-no-manager` 一一对应；handler 里的 `FlyAdmin` 按登记的那一份自己构造它。
///
/// ```
/// use kxed_livecell_fly::account::{FlyActor, ManagerGuard, TenantRole};
///
/// assert!(ManagerGuard::keep(&[]).is_none());
/// let roles = [TenantRole::manager("admin"), TenantRole::new("member")];
/// let actor = FlyActor::trusted_unchecked(7);
/// let guard = ManagerGuard::keep(&["admin"]).unwrap().with_actor(actor, &roles);
/// assert_eq!(guard.managers(), ["admin"]);
/// assert_eq!(guard.actor(), Some(actor));
/// assert!(guard.check_grant("member", Some("admin")).is_ok());
/// assert!(guard.check_grant("legacy", Some("admin")).is_err());
/// assert!(ManagerGuard::ALLOW_NONE.managers().is_empty());
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ManagerGuard<'a> {
    managers: &'a [&'a str],
    actor: Option<Actor<'a>>,
    operators: Option<&'a Operators>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Actor<'a> {
    user: FlyActor,
    roles: &'a [TenantRole],
}

/// 实现方在事务里锁住行之后读到的事实，交给 [`ManagerGuard::check`]。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ManagerFacts<'a> {
    /// 目标成员现在的角色。
    pub target: &'a str,
    /// 目标之外还有角色在 [`ManagerGuard::managers`] 里的成员。
    pub other_manager: bool,
    /// [`ManagerGuard::actor`] 现在在这个租户里的角色，不是成员时为 `None`；守卫没带调用者时不读。
    pub actor_role: Option<&'a str>,
}

impl<'a> ManagerGuard<'a> {
    /// 有意允许租户里不再有管理员，只用于运维操作。
    pub const ALLOW_NONE: Self = Self {
        managers: &[],
        actor: None,
        operators: None,
    };

    /// 这次改动会让清单里角色的最后一个成员失去这种角色时拒绝，返回 `LastManager`。清单为空时返回 `None`：
    /// 空清单什么都保不住，有意清空写 [`Self::ALLOW_NONE`]。
    pub fn keep(managers: &'a [&'a str]) -> Option<Self> {
        (!managers.is_empty()).then_some(Self {
            managers,
            actor: None,
            operators: None,
        })
    }

    /// 带上调用者 `actor`（`FlyAccounts::actor_of` 取得）与应用的租户角色 `roles`（按权限从高到低）：调用者此刻要是 `roles` 里的管理员，
    /// 不能改自己，目标的现有角色与新角色都要在 `roles` 里且不高于他，否则返回 `Denied`；不在 `roles` 里的角色（旧角色、运维角色）只有运维能动。
    pub fn with_actor(self, actor: FlyActor, roles: &'a [TenantRole]) -> Self {
        Self {
            actor: Some(Actor { user: actor, roles }),
            ..self
        }
    }

    /// 守卫判定的租户 `tenant` 是 `operators.tenant` 时挂上登记的 [`Operators`]（取 `FlyAccounts::operators()`），调用者的角色在 `operators.roles` 里时不受上限；
    /// 其他租户里同名的角色不是运维，`None`（没有登记）同样如此，先前挂上的运维范围一并去掉。没挂时运维角色与其他不在 `roles` 里的角色一样谁都改不了。
    pub fn with_operators_in(self, operators: Option<&'a Operators>, tenant: &str) -> Self {
        Self {
            operators: operators.filter(|operators| operators.tenant == tenant),
            ..self
        }
    }

    /// 加入成员前的判定，`actor_role` 是调用者此刻在这个租户里的角色：与 [`Self::check`] 同一个授予上限，
    /// 调用者要是管理员且 `role` 在清单里、不高于他，否则返回 `Denied`；没带调用者时放行。加入不锁行，判定按读数做。
    pub fn check_grant(&self, role: &str, actor_role: Option<&str>) -> Result<(), AccountError> {
        let Some(actor) = self.actor else {
            return Ok(());
        };
        if actor_role.is_some_and(|own| self.is_operator(own)) {
            return Ok(());
        }
        match actor.rank_of(actor_role) {
            Some(actor_rank) if actor.within(role, actor_rank) => Ok(()),
            _ => Err(AccountError::Denied),
        }
    }

    fn is_operator(&self, role: &str) -> bool {
        self.operators
            .is_some_and(|operators| operators.roles.iter().any(|known| known == role))
    }

    /// 要在事务里锁住并核对的管理员角色，[`Self::ALLOW_NONE`] 时为空。
    pub fn managers(&self) -> &'a [&'a str] {
        self.managers
    }

    /// 带了调用者时是 [`Self::with_actor`] 收到的那一个，实现方按 `actor.id()` 连同目标行一起锁住它的成员行。
    pub fn actor(&self) -> Option<FlyActor> {
        self.actor.map(|actor| actor.user)
    }

    /// 改动账户 `user` 前的判定，`role` 为新角色，`None` 是移出；不放行时什么都不要写。
    pub fn check(
        &self,
        user: i64,
        role: Option<&str>,
        facts: ManagerFacts<'_>,
    ) -> Result<(), AccountError> {
        if let Some(actor) = self.actor {
            let allowed = actor.user.id() != user
                && (facts.actor_role.is_some_and(|own| self.is_operator(own))
                    || actor.rank_of(facts.actor_role).is_some_and(|actor_rank| {
                        actor.within(facts.target, actor_rank)
                            && role.is_none_or(|role| actor.within(role, actor_rank))
                    }));
            if !allowed {
                return Err(AccountError::Denied);
            }
        }
        let manages = |role: &str| self.managers.contains(&role);
        if manages(facts.target) && !facts.other_manager && !role.is_some_and(manages) {
            return Err(AccountError::LastManager);
        }
        Ok(())
    }
}

impl Actor<'_> {
    /// 调用者是 `roles` 里的管理员时，他的角色在清单里的位置。
    fn rank_of(&self, own: Option<&str>) -> Option<usize> {
        own.filter(|own| is_manager(self.roles, own))
            .and_then(|own| position(self.roles, own))
    }

    /// `role` 在清单里，且不高于位置为 `actor_rank` 的调用者。
    fn within(&self, role: &str, actor_rank: usize) -> bool {
        position(self.roles, role).is_some_and(|rank| rank >= actor_rank)
    }
}

fn position(roles: &[TenantRole], role: &str) -> Option<usize> {
    roles.iter().position(|known| known.name() == role)
}

/// 角色在 `roles` 里的位置，越小越高；不在清单里的排在最后，页面据此报「未知角色」，守卫不放行。
pub(super) fn rank(roles: &[TenantRole], role: &str) -> usize {
    position(roles, role).unwrap_or(usize::MAX)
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

    fn facts<'a>(target: &'a str, other: bool, actor_role: Option<&'a str>) -> ManagerFacts<'a> {
        ManagerFacts {
            target,
            other_manager: other,
            actor_role,
        }
    }

    #[test]
    fn keeping_managers_refuses_only_the_last_one() {
        let keep = ManagerGuard::keep(&["owner", "admin"]).unwrap();
        let last = facts("admin", false, None);
        assert_eq!(
            keep.check(2, Some("member"), last),
            Err(AccountError::LastManager)
        );
        assert_eq!(keep.check(2, None, last), Err(AccountError::LastManager));
        assert_eq!(keep.check(2, Some("owner"), last), Ok(()));
        assert_eq!(keep.check(2, None, facts("admin", true, None)), Ok(()));
        assert_eq!(keep.check(2, None, facts("member", false, None)), Ok(()));
        assert_eq!(keep.check(2, None, facts("legacy", false, None)), Ok(()));
        let none = ManagerGuard::ALLOW_NONE;
        assert_eq!(none.check(2, None, last), Ok(()));
    }

    #[test]
    fn an_empty_list_is_not_a_guard() {
        assert_eq!(ManagerGuard::keep(&[]), None);
        assert_eq!(ManagerGuard::ALLOW_NONE.actor(), None);
    }

    /// 调用者的角色在事务里读出：已被降级、目标或新角色高于他或不在清单里、改的是自己，都不写。
    #[test]
    fn the_actor_is_checked_against_the_locked_rows() {
        let guard = ManagerGuard::keep(&["owner", "admin"])
            .unwrap()
            .with_actor(FlyActor::trusted_unchecked(1), ROLES);
        let admin = Some("admin");
        assert_eq!(
            guard.check(2, Some("member"), facts("member", true, admin)),
            Ok(())
        );
        assert_eq!(
            guard.check(2, Some("admin"), facts("member", true, admin)),
            Ok(())
        );
        let denied = Err(AccountError::Denied);
        assert_eq!(
            guard.check(2, None, facts("member", true, Some("member"))),
            denied
        );
        assert_eq!(guard.check(2, None, facts("member", true, None)), denied);
        assert_eq!(guard.check(2, None, facts("owner", true, admin)), denied);
        assert_eq!(
            guard.check(2, Some("owner"), facts("member", true, admin)),
            denied
        );
        assert_eq!(
            guard.check(1, Some("member"), facts("admin", true, admin)),
            denied
        );
    }

    /// 不在清单里的角色按越权拒绝：没挂 `with_operators_in` 的守卫分不出它是不是运维角色，改走、移出与改成它都不写。
    #[test]
    fn an_unlisted_role_is_denied_without_operators() {
        let guard = ManagerGuard::keep(&["owner", "admin"])
            .unwrap()
            .with_actor(FlyActor::trusted_unchecked(1), ROLES);
        let owner = Some("owner");
        let denied = Err(AccountError::Denied);
        assert_eq!(
            guard.check(2, Some("member"), facts("legacy", true, owner)),
            denied
        );
        assert_eq!(guard.check(2, None, facts("operator", true, owner)), denied);
        assert_eq!(
            guard.check(2, Some("legacy"), facts("member", true, owner)),
            denied
        );
        assert_eq!(guard.check_grant("legacy", owner), denied);
        assert_eq!(
            guard.check(2, Some("member"), facts("member", true, Some("legacy"))),
            denied
        );
    }

    /// 加入按读到的调用者角色判定：不是管理员、或新角色高于他时拒绝。
    #[test]
    fn a_grant_stays_within_the_actor_role() {
        let guard = ManagerGuard::keep(&["owner", "admin"])
            .unwrap()
            .with_actor(FlyActor::trusted_unchecked(1), ROLES);
        assert_eq!(guard.check_grant("member", Some("admin")), Ok(()));
        assert_eq!(guard.check_grant("admin", Some("admin")), Ok(()));
        assert_eq!(guard.check_grant("owner", Some("owner")), Ok(()));
        let denied = Err(AccountError::Denied);
        assert_eq!(guard.check_grant("owner", Some("admin")), denied);
        assert_eq!(guard.check_grant("member", Some("member")), denied);
        assert_eq!(guard.check_grant("member", None), denied);
        let unguarded = ManagerGuard::ALLOW_NONE;
        assert_eq!(unguarded.check_grant("owner", None), Ok(()));
    }

    /// 运维不受上限，能授予、改走或移出运维角色与旧角色，但不能改自己；租户管理员照样动不了它们。
    #[test]
    fn only_an_operator_touches_an_operator_role() {
        let operators = Operators::new("ops", ["operator"]);
        let guard = ManagerGuard::keep(&["owner", "admin"])
            .unwrap()
            .with_actor(FlyActor::trusted_unchecked(1), ROLES)
            .with_operators_in(Some(&operators), "ops");
        let (admin, operator) = (Some("admin"), Some("operator"));
        let denied = Err(AccountError::Denied);
        assert_eq!(guard.check_grant("operator", admin), denied);
        assert_eq!(guard.check_grant("operator", Some("owner")), denied);
        assert_eq!(
            guard.check(2, Some("operator"), facts("member", true, admin)),
            denied
        );
        assert_eq!(
            guard.check(2, Some("member"), facts("operator", true, admin)),
            denied
        );
        assert_eq!(guard.check(2, None, facts("operator", true, admin)), denied);
        assert_eq!(guard.check_grant("operator", operator), Ok(()));
        assert_eq!(guard.check_grant("owner", operator), Ok(()));
        assert_eq!(
            guard.check(2, Some("member"), facts("operator", true, operator)),
            Ok(())
        );
        assert_eq!(
            guard.check(2, None, facts("legacy", true, operator)),
            Ok(())
        );
        assert_eq!(
            guard.check(1, None, facts("operator", true, operator)),
            denied
        );
    }

    /// 业务租户里角色名恰好是运维角色的成员不是运维：守卫判定的租户不是 `operators.tenant` 或没有登记时不挂运维范围，先前挂上的也去掉。
    #[test]
    fn an_operator_role_name_outside_the_operator_tenant_is_not_an_operator() {
        let operators = Operators::new("ops", ["operator"]);
        let scoped = ManagerGuard::keep(&["owner", "admin"])
            .unwrap()
            .with_actor(FlyActor::trusted_unchecked(1), ROLES)
            .with_operators_in(Some(&operators), "ops");
        let guard = scoped.with_operators_in(Some(&operators), "acme");
        let operator = Some("operator");
        let denied = Err(AccountError::Denied);
        assert_eq!(scoped.with_operators_in(None, "ops"), guard);
        assert_eq!(guard.check_grant("owner", operator), denied);
        assert_eq!(guard.check(2, None, facts("owner", true, operator)), denied);
        assert_eq!(
            guard.check(2, Some("member"), facts("legacy", true, operator)),
            denied
        );
    }
}
