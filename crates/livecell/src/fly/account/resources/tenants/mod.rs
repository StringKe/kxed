//! 多租户管理页（仅 `Tenancy::Multi` 生效）：列出租户、查看租户与开通新租户（单事务建租户并指派首位管理员）。
//! `Tenancy::Single` 模式下该资源对所有人完全隐藏并拒绝全部读写操作。

mod contract;
mod presentation;

use super::roles::{Operators, OperatorsError, TenantRoles};
use super::{denied, input_failure, Accounts, Read};
use crate::fly::account::{
    is_valid_account_name, is_valid_tenant_id, AccountError, SharedAccountService, Tenancy,
};
use crate::fly::{ResourceError, ResourceErrorKind};
use crate::sdui::{cell_text, Viewer};
use serde_json::Value;
use std::marker::PhantomData;
use std::sync::Arc;

const SOURCE: &str = "tenants_page";

/// 多租户管理资源；`R` 是应用的租户角色，开通租户时把指定已有账户设为 `R` 的第一个管理员角色。
pub struct TenantsResource<R> {
    accounts: Accounts,
    operators: Arc<Operators>,
    tenancy: Tenancy,
    roles: PhantomData<fn() -> R>,
}

impl<R> Clone for TenantsResource<R> {
    fn clone(&self) -> Self {
        Self {
            accounts: self.accounts.clone(),
            operators: self.operators.clone(),
            tenancy: self.tenancy,
            roles: PhantomData,
        }
    }
}

impl<R: TenantRoles> TenantsResource<R> {
    /// 构造多租户管理资源（默认 `Tenancy::Multi`，经 `FlyAccounts::tenants_resource` 自动对齐宿主 `Tenancy`）。
    pub fn new(
        service: SharedAccountService,
        guard: impl AsRef<str>,
        operators: Operators,
    ) -> Result<Self, OperatorsError> {
        Ok(Self {
            accounts: Accounts::new(service, guard.as_ref()),
            operators: operators.shared::<R>()?,
            tenancy: Tenancy::Multi,
            roles: PhantomData,
        })
    }

    /// 对齐宿主租户模式：`Tenancy::Single` 时对所有人隐藏并拒绝全部访问。
    #[must_use]
    pub fn tenancy(mut self, tenancy: Tenancy) -> Self {
        self.tenancy = tenancy;
        self
    }

    pub(super) fn first_manager_role() -> Option<&'static str> {
        R::managers().first().copied()
    }

    async fn operator(&self, viewer: &Viewer, read: Read) -> Result<Option<i64>, ResourceError> {
        if self.tenancy.is_single() {
            return Ok(None);
        }
        let tenant = self.operators.tenant.as_str();
        let in_tenant = viewer.tenant() == Some(tenant);
        let Some(actor) = self.accounts.actor(viewer).filter(|_| in_tenant) else {
            return Ok(None);
        };
        let role = self.accounts.find_role(actor, tenant, read).await?;
        let is_operator = role.is_some_and(|role| self.operators.roles.contains(&role));
        Ok(is_operator.then_some(actor))
    }

    async fn require_operator(&self, viewer: &Viewer, read: Read) -> Result<i64, ResourceError> {
        self.operator(viewer, read).await?.ok_or_else(denied)
    }

    async fn provision(&self, data: &Value) -> Result<(String, i64), ResourceError> {
        let role = Self::first_manager_role().ok_or_else(denied)?;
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
