use super::{admin_log, denied, input_failure, MembersWithRoles, Scope, SOURCE};
use crate::fly::account::{AccountError, AccountLifecycleEvent};
use crate::fly::ResourceError;

impl<R> MembersWithRoles<R> {
    pub(super) async fn change(
        &self,
        scope: &Scope,
        id: i64,
        role: Option<&str>,
    ) -> Result<(), ResourceError> {
        let admin = self.accounts.admin()?;
        let changed = match role {
            Some(role) => admin.update_member_in_tenant(id, &scope.tenant, role).await,
            None => admin.remove_member_in_tenant(id, &scope.tenant).await,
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
