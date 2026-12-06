mod apps;
mod bindings;
mod roles;
mod scripts;
#[cfg(test)]
mod tests;

use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::{
    compute_resolved_access, validate_non_empty, IamStore, RoleFilter, RolePage, UserRoleFilter,
    UserRolePage,
};
use crate::mesh::iam::types::{AppManifest, DeletedRole, IamRole, ResolvedAccess};
use crate::redis::RedisPool;
use futures_util::future::BoxFuture;
use scripts::{
    apps_key, bound_users_key, format_app_prefix, normalize_prefix, role_assignees_key, roles_key,
    user_roles_key, user_tenants_key,
};

/// `RedisIamStore` 默认键前缀。
pub const DEFAULT_REDIS_PREFIX: &str = "kxed:mesh_iam";

/// 基于 [`RedisPool`] 的持久化 [`IamStore`]，原生兼容 Redis/Valkey 与 Cluster 单槽安全。
#[derive(Clone, Debug)]
pub struct RedisIamStore {
    pool: RedisPool,
    prefix: String,
}

impl RedisIamStore {
    /// 使用给定 [`RedisPool`] 与默认键前缀构造存储实例。
    pub fn new(pool: RedisPool) -> Self {
        Self {
            pool,
            prefix: DEFAULT_REDIS_PREFIX.to_owned(),
        }
    }

    /// 结合 `app.slug` 构造按应用命名空间隔离的存储实例（前缀为 `kxed:mesh_iam:<app_slug>`）。
    pub fn for_app(pool: RedisPool, app_slug: &str) -> Self {
        Self {
            pool,
            prefix: format_app_prefix(app_slug),
        }
    }

    /// 显式覆盖键前缀（自动去除尾部多余冒号）。
    #[must_use]
    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self {
        let cleaned = normalize_prefix(&prefix.into());
        if !cleaned.is_empty() {
            self.prefix = cleaned;
        }
        self
    }

    /// 返回当前生效的键前缀。
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// 返回应用清单 Hash 键名：`<prefix>:apps`。
    pub fn apps_key(&self) -> String {
        apps_key(&self.prefix)
    }

    /// 返回角色字典 Hash 键名：`<prefix>:roles`。
    pub fn roles_key(&self) -> String {
        roles_key(&self.prefix)
    }

    /// 返回指定角色的反向归属用户索引 Set 键名：`<prefix>:role_assignees:<role_id>`。
    pub fn role_assignees_key(&self, role_id: &str) -> String {
        role_assignees_key(&self.prefix, role_id)
    }

    /// 返回全局已绑定角色的用户索引 Set 键名：`<prefix>:bound_users`。
    pub fn bound_users_key(&self) -> String {
        bound_users_key(&self.prefix)
    }

    /// 返回主体在指定租户下的角色集合 Set 键名：`<prefix>:{user:<escaped>}:roles:<tenant_id>`。
    pub fn user_roles_key(&self, user_id: &str, tenant_id: &str) -> String {
        user_roles_key(&self.prefix, user_id, tenant_id)
    }

    /// 返回主体已绑定租户索引 Set 键名：`<prefix>:{user:<escaped>}:user_tenants`。
    pub fn user_tenants_key(&self, user_id: &str) -> String {
        user_tenants_key(&self.prefix, user_id)
    }
}

impl IamStore for RedisIamStore {
    fn upsert_role(&self, role: IamRole) -> BoxFuture<'_, Result<IamRole, IamError>> {
        Box::pin(async move { self.upsert_role_impl(role).await })
    }

    fn get_role(&self, role_id: &str) -> BoxFuture<'_, Result<Option<IamRole>, IamError>> {
        let role_id = role_id.to_owned();
        Box::pin(async move { self.get_role_impl(&role_id).await })
    }

    fn get_role_by_slug(&self, slug: &str) -> BoxFuture<'_, Result<Option<IamRole>, IamError>> {
        let slug = slug.to_owned();
        Box::pin(async move { self.get_role_by_slug_impl(&slug).await })
    }

    fn list_roles(
        &self,
        filter: RoleFilter,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'_, Result<RolePage, IamError>> {
        Box::pin(async move { self.list_roles_impl(filter, offset, limit).await })
    }

    fn delete_role(&self, role_id: &str) -> BoxFuture<'_, Result<DeletedRole, IamError>> {
        let role_id = role_id.to_owned();
        Box::pin(async move { self.delete_role_impl(&role_id).await })
    }

    fn assign_role(
        &self,
        user_id: &str,
        tenant_id: &str,
        role_id: &str,
    ) -> BoxFuture<'_, Result<bool, IamError>> {
        let (u, t, r) = (user_id.to_owned(), tenant_id.to_owned(), role_id.to_owned());
        Box::pin(async move { self.assign_role_impl(&u, &t, &r).await })
    }

    fn unassign_role(
        &self,
        user_id: &str,
        tenant_id: &str,
        role_id: &str,
    ) -> BoxFuture<'_, Result<bool, IamError>> {
        let (u, t, r) = (user_id.to_owned(), tenant_id.to_owned(), role_id.to_owned());
        Box::pin(async move { self.unassign_role_impl(&u, &t, &r).await })
    }

    fn set_user_roles(
        &self,
        user_id: &str,
        tenant_id: &str,
        role_ids: &[String],
    ) -> BoxFuture<'_, Result<Vec<String>, IamError>> {
        let (u, t, ids) = (user_id.to_owned(), tenant_id.to_owned(), role_ids.to_vec());
        Box::pin(async move { self.set_user_roles_impl(&u, &t, &ids).await })
    }

    fn list_user_roles(
        &self,
        user_id: &str,
        tenant_id: &str,
    ) -> BoxFuture<'_, Result<Vec<IamRole>, IamError>> {
        let (u, t) = (user_id.to_owned(), tenant_id.to_owned());
        Box::pin(async move { self.list_user_roles_impl(&u, &t).await })
    }

    fn list_user_role_bindings(
        &self,
        filter: UserRoleFilter,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'_, Result<UserRolePage, IamError>> {
        Box::pin(async move {
            self.list_user_role_bindings_impl(filter, offset, limit)
                .await
        })
    }

    fn list_role_assignees(
        &self,
        role_id: &str,
    ) -> BoxFuture<'_, Result<Vec<(String, String)>, IamError>> {
        let role_id = role_id.to_owned();
        Box::pin(async move { self.list_role_assignees_impl(&role_id).await })
    }

    fn revoke_user_all(&self, user_id: &str) -> BoxFuture<'_, Result<u64, IamError>> {
        let user_id = user_id.to_owned();
        Box::pin(async move { self.revoke_user_all_impl(&user_id).await })
    }

    fn resolve_access(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> BoxFuture<'_, Result<ResolvedAccess, IamError>> {
        let (u, t, a) = (
            user_id.to_owned(),
            tenant_id.to_owned(),
            app_slug.to_owned(),
        );
        Box::pin(async move {
            validate_non_empty("user_id", &u)?;
            validate_non_empty("tenant_id", &t)?;
            validate_non_empty("app_slug", &a)?;
            let roles = self.list_user_roles_impl(&u, &t).await?;
            let apps = self.load_apps().await?;
            Ok(compute_resolved_access(&u, &t, &a, &roles, &apps))
        })
    }

    fn register_app(&self, manifest: AppManifest) -> BoxFuture<'_, Result<(), IamError>> {
        Box::pin(async move { self.register_app_impl(manifest).await })
    }

    fn remove_app(&self, app_slug: &str) -> BoxFuture<'_, Result<bool, IamError>> {
        let app_slug = app_slug.to_owned();
        Box::pin(async move { self.delete_app(&app_slug).await })
    }

    fn list_apps(&self) -> BoxFuture<'_, Result<Vec<AppManifest>, IamError>> {
        Box::pin(async move { self.load_apps().await })
    }
}

fn redis_err(operation: &'static str) -> impl Fn(crate::redis::fred::error::Error) -> IamError {
    move |error| IamError::Unavailable {
        message: format!("redis {operation}: {error}"),
    }
}
