//! 多租户管理页（仅 `Tenancy::Multi` 生效）：列出租户、查看租户与开通新租户。
//! 授权判定纯调用 `kxed_core::auth::Authorizer`（默认动作 `Account::Action::ManageTenants`）。

mod contract;
mod presentation;

use super::{denied, input_failure, Accounts};
use crate::fly::account::{
    is_valid_account_name, is_valid_tenant_id, AccountError, SharedAccountService, Tenancy,
};
use crate::fly::resource::authz_error_to_resource_error;
use crate::fly::{ResourceError, ResourceErrorKind};
use crate::sdui::{cell_text, Viewer};
use serde_json::Value;
use std::sync::Arc;

const SOURCE: &str = "tenants_page";
pub const ACTION_MANAGE_TENANTS: &str = "Account::Action::ManageTenants";

/// 多租户管理资源（纯 `kxed_core::auth` 调用方）。
#[derive(Clone)]
pub struct TenantsResource {
    accounts: Accounts,
    action: Arc<str>,
    initial_role: Option<Arc<str>>,
    tenancy: Tenancy,
}

impl TenantsResource {
    pub fn new(service: SharedAccountService, guard: impl AsRef<str>) -> Self {
        Self {
            accounts: Accounts::new(service, guard.as_ref()),
            action: Arc::from(ACTION_MANAGE_TENANTS),
            initial_role: None,
            tenancy: Tenancy::Multi,
        }
    }

    pub fn with_action(mut self, action: impl Into<Arc<str>>) -> Self {
        self.action = action.into();
        self
    }

    /// 应用指定新租户首位成员的角色。未配置或角色名无效时，获授权的用户只能查看租户。
    pub fn with_initial_role(mut self, role: impl Into<Arc<str>>) -> Self {
        let role = role.into();
        self.initial_role = is_valid_account_name(&role).then_some(role);
        self
    }

    /// 对齐宿主租户模式：`Tenancy::Single` 时对所有人隐藏并拒绝全部访问。
    #[must_use]
    pub fn tenancy(mut self, tenancy: Tenancy) -> Self {
        self.tenancy = tenancy;
        self
    }

    async fn authorized_actor(&self, viewer: &Viewer) -> Result<Option<i64>, ResourceError> {
        if self.tenancy.is_single() {
            return Ok(None);
        }
        let Some(actor) = self.accounts.actor(viewer) else {
            return Ok(None);
        };
        let allowed = viewer
            .can_action(self.action.as_ref())
            .await
            .map_err(authz_error_to_resource_error)?;
        Ok(allowed.then_some(actor))
    }

    async fn require_authorized_actor(&self, viewer: &Viewer) -> Result<i64, ResourceError> {
        self.authorized_actor(viewer).await?.ok_or_else(denied)
    }

    async fn provision(&self, data: &Value, role: &str) -> Result<(String, i64), ResourceError> {
        let id = field(data, "id");
        let name = field(data, "name");
        if !is_valid_tenant_id(&id) {
            return Err(input_failure(AccountError::InvalidName, "id"));
        }
        if !is_valid_account_name(&name) {
            return Err(input_failure(AccountError::InvalidName, "name"));
        }
        let admin = self.accounts.admin()?;
        let unknown = || {
            ResourceError::builtin(ResourceErrorKind::NotFound, "fly-members-unknown-user")
                .on_field("username")
        };
        let Some(user) = admin.find_user_id(&field(data, "username")).await? else {
            return Err(unknown());
        };
        let created = admin.provision_tenant(&id, &name, user, role).await;
        let created = created.map_err(|error| match error {
            AccountError::NotFound => unknown(),
            other => input_failure(other, "id"),
        })?;
        if created {
            return Ok((id, user));
        }
        let taken = ResourceError::builtin(ResourceErrorKind::Conflict, "fly-tenants-exists");
        Err(taken.on_field("id"))
    }
}

fn field(data: &Value, name: &str) -> String {
    cell_text(data.get(name)).trim().to_owned()
}
