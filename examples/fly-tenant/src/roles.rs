//! 业务租户的角色名常量与统一 `Authorizer` 实现。

use crate::seed::OPERATIONS;
use kxed::auth::{
    AttrValue, Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason,
    FilterPlan, FilterRequest,
};
use kxed::plugins::livecell::fly::account::MemberRoleOptions;
use kxed::plugins::livecell::{FlyAccounts, Text, Viewer};
use std::sync::{Arc, OnceLock};

pub const ADMIN: &str = "admin";
pub const MEMBER: &str = "member";
pub const BUSINESS_ROLES: &[&str] = &[ADMIN, MEMBER];

pub fn may_manage_members(tenant: &str, role: Option<&str>) -> bool {
    tenant != OPERATIONS && role == Some(ADMIN)
}

#[derive(Clone)]
pub struct BusinessRoles;

impl MemberRoleOptions for BusinessRoles {
    const OPTIONS: &'static [(&'static str, Text)] = &[
        (ADMIN, Text::msg("role-admin")),
        (MEMBER, Text::msg("role-member")),
    ];
}

/// 全站用户管理页只给运维租户里的这个角色。
pub const OPERATOR: &str = "operator";

pub fn role_labels() -> impl Iterator<Item = (&'static str, Text)> {
    BusinessRoles::OPTIONS
        .iter()
        .cloned()
        .chain([(OPERATOR, Text::msg("role-operator"))])
}

/// 订单与业务租户角色的统一授权判定器：实时读取当前成员表，支持角色撤销立即生效。
#[derive(Clone, Default)]
pub struct TenantAuthorizer(Arc<OnceLock<Arc<FlyAccounts>>>);

impl TenantAuthorizer {
    pub fn install(&self, accounts: Arc<FlyAccounts>) {
        let _ = self.0.set(accounts);
    }

    fn accounts(&self) -> Result<&FlyAccounts, AuthzError> {
        self.0
            .get()
            .map(Arc::as_ref)
            .ok_or_else(|| AuthzError::Unavailable("fly accounts are not ready yet".to_owned()))
    }

    async fn resolve_role(&self, request: &AuthzRequest) -> Result<Option<String>, AuthzError> {
        let mut viewer = Viewer::authenticated(request.principal.id().to_owned())
            .with_guard(request.principal.entity_type());
        if let Some(tenant) = request.context.tenant.as_deref() {
            viewer = viewer.with_tenant(tenant.to_owned());
        }
        self.accounts()?
            .member_role_of(&viewer)
            .await
            .map_err(|error| AuthzError::Unavailable(error.to_string()))
    }

    async fn allows_management(
        &self,
        request: &AuthzRequest,
        role: &str,
    ) -> Result<bool, AuthzError> {
        let Some(tenant) = request.context.tenant.as_deref() else {
            return Ok(false);
        };
        if request.context.is_restricted_token {
            return Ok(false);
        }
        let operator =
            tenant == OPERATIONS && role == OPERATOR && request.context.impersonator.is_none();
        match request.action.as_str() {
            "Account::Action::ManageMembers" => Ok(may_manage_members(tenant, Some(role))),
            "Account::Action::ManageUsers"
            | "Account::Action::ManageTenants"
            | "Ops::Action::ManageQueues"
            | "Ops::Action::ManageDeadLetters"
            | "Ops::Action::\"ManageOps\""
            | "Settings::Action::\"ManageSettings\"" => Ok(operator),
            "Auth::Action::\"Impersonate\"" if operator => {
                crate::impersonation::allows_target(self.accounts()?, request)
                    .await
                    .map_err(|error| AuthzError::Unavailable(error.to_string()))
            }
            _ => Ok(false),
        }
    }
}

impl Authorizer for TenantAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            let Some(role) = self.resolve_role(request).await? else {
                return Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                ));
            };
            if let Some(expected_role) = request.action.strip_prefix("role:") {
                let allowed = role == expected_role;
                return Ok(if allowed {
                    AuthzDecision::allow(vec!["tenant-role".into()], 0)
                } else {
                    AuthzDecision::deny(Vec::new(), DenyReason::NoMatchingPermit, 0)
                });
            }
            if self.allows_management(request, &role).await? {
                return Ok(AuthzDecision::allow(vec!["tenant-management".into()], 0));
            }
            let is_business_member = BUSINESS_ROLES.contains(&role.as_str());
            let order_tenant = match request.resource_attrs.get("tenant_id") {
                Some(AttrValue::String(tenant)) => Some(tenant.as_str()),
                _ => None,
            };
            let same_tenant =
                order_tenant.is_some() && request.context.tenant.as_deref() == order_tenant;
            if !is_business_member || !same_tenant {
                return Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                ));
            }
            let created_by = match request.resource_attrs.get("created_by") {
                Some(AttrValue::Int(id)) => Some(*id),
                _ => None,
            };
            let subject_id = request.principal.id().parse::<i64>().ok();
            let is_creator = created_by.is_some() && created_by == subject_id;
            let allowed = match request.action.as_str() {
                "view" => true,
                "update" | "delete" | "restore" => role == ADMIN || is_creator,
                "ship" => role == ADMIN,
                _ => false,
            };
            Ok(if allowed {
                AuthzDecision::allow(vec!["order-policy".into()], 0)
            } else {
                AuthzDecision::deny(Vec::new(), DenyReason::NoMatchingPermit, 0)
            })
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::DenyAll) })
    }
}
