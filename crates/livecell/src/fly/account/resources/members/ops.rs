use super::roles::TenantRoles;
use super::{admin_log, denied, input_failure, MembersResource, Scope, SOURCE};
use crate::fly::account::{AccountError, AccountLifecycleEvent, FlyActor, ManagerGuard};
use crate::fly::ResourceError;

impl<R: TenantRoles> MembersResource<R> {
    /// 改角色（`role` 为新角色）或移出；改动会让租户里没有管理员时什么都不改，页面显示 `LastManager` 的文案。
    /// 上面按读数判定的授予上限与可管范围，在写入的事务里按锁住的行再判一次，调用者与目标在其间被别人改了角色时不写。
    pub(super) async fn change(
        &self,
        scope: &Scope,
        id: i64,
        role: Option<&str>,
    ) -> Result<(), ResourceError> {
        let managers = R::managers();
        let guard = ManagerGuard::keep(&managers).ok_or_else(denied)?;
        let guard = guard.with_actor(FlyActor::trusted_unchecked(scope.actor), R::ROLES);
        let admin = self.accounts.admin()?;
        let changed = match role {
            Some(role) => {
                admin
                    .update_member_in_tenant(id, &scope.tenant, role, guard)
                    .await
            }
            None => {
                admin
                    .remove_member_in_tenant(id, &scope.tenant, guard)
                    .await
            }
        };
        self.members.forget(&(scope.tenant.clone(), id));
        changed.map_err(|error| match error {
            AccountError::Denied => denied(),
            other => input_failure(other, "role"),
        })?;
        let (action, event) = match role {
            Some(role) => (
                "member.update",
                AccountLifecycleEvent::MemberRoleChanged {
                    user_id: id,
                    tenant_id: scope.tenant.clone(),
                    role: role.to_owned(),
                },
            ),
            None => (
                "member.remove",
                AccountLifecycleEvent::MemberRemoved {
                    user_id: id,
                    tenant_id: scope.tenant.clone(),
                },
            ),
        };
        if let Some(sink) = &self.lifecycle {
            sink(event).await;
        }
        let tenant = Some(scope.tenant.as_str());
        admin_log::record(
            SOURCE,
            scope.actor,
            scope.impersonator,
            action,
            id,
            tenant,
            role,
        );
        Ok(())
    }
}
