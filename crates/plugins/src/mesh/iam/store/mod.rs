mod memory;
#[cfg(feature = "mesh-iam-redis")]
mod redis;
#[cfg(feature = "mesh-iam-sql")]
mod schema;
#[cfg(feature = "mesh-iam-sql")]
mod sql;
#[cfg(feature = "mesh-iam-sql")]
mod sql_apps;
#[cfg(feature = "mesh-iam-sql")]
mod sql_bindings;
#[cfg(feature = "mesh-iam-sql")]
mod sql_roles;

pub use memory::MemoryIamStore;
#[cfg(feature = "mesh-iam-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "mesh-iam-redis")))]
pub use redis::{RedisIamStore, DEFAULT_REDIS_PREFIX};
#[cfg(feature = "mesh-iam-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "mesh-iam-sql")))]
pub use schema::{iam_migrations, IAM_APPS_TABLE, IAM_ROLES_TABLE, IAM_USER_ROLES_TABLE};
#[cfg(feature = "mesh-iam-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "mesh-iam-sql")))]
pub use sql::SqlIamStore;

use crate::mesh::iam::error::IamError;
use crate::mesh::iam::types::{
    is_app_permission, AccessibleApp, AppManifest, DeletedRole, IamRole, ResolvedAccess,
    UserRoleAssignment, WILDCARD_APP_SLUG,
};
use futures_util::future::BoxFuture;
use std::collections::{BTreeMap, BTreeSet};

/// 角色分页查询过滤条件。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoleFilter {
    pub search: Option<String>,
    pub is_super_admin: Option<bool>,
}

impl RoleFilter {
    pub(crate) fn matches(&self, role: &IamRole) -> bool {
        if let Some(expected) = self.is_super_admin {
            if role.is_super_admin != expected {
                return false;
            }
        }
        if let Some(q) = self.search.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let needle = q.to_ascii_lowercase();
            let hit = role.id.to_ascii_lowercase().contains(&needle)
                || role.slug.to_ascii_lowercase().contains(&needle)
                || role.name.to_ascii_lowercase().contains(&needle)
                || role
                    .description
                    .as_deref()
                    .is_some_and(|d| d.to_ascii_lowercase().contains(&needle));
            if !hit {
                return false;
            }
        }
        true
    }
}

/// 角色分页查询结果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RolePage {
    pub items: Vec<IamRole>,
    pub total: u64,
}

/// 用户角色分配分页查询过滤条件。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserRoleFilter {
    pub user_id: Option<String>,
    pub tenant_id: Option<String>,
    pub role_id: Option<String>,
    pub search: Option<String>,
}

impl UserRoleFilter {
    pub(crate) fn matches(&self, item: &UserRoleAssignment) -> bool {
        if let Some(uid) = self.user_id.as_deref().filter(|s| !s.is_empty()) {
            if item.user_id != uid {
                return false;
            }
        }
        if let Some(tid) = self.tenant_id.as_deref().filter(|s| !s.is_empty()) {
            if item.tenant_id != tid {
                return false;
            }
        }
        if let Some(rid) = self.role_id.as_deref().filter(|s| !s.is_empty()) {
            if !item.role_ids.iter().any(|id| id == rid) {
                return false;
            }
        }
        if let Some(q) = self.search.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let needle = q.to_ascii_lowercase();
            let hit = item.user_id.to_ascii_lowercase().contains(&needle)
                || item.tenant_id.to_ascii_lowercase().contains(&needle)
                || item
                    .role_slugs
                    .iter()
                    .any(|s| s.to_ascii_lowercase().contains(&needle))
                || item
                    .role_names
                    .iter()
                    .any(|n| n.to_ascii_lowercase().contains(&needle));
            if !hit {
                return false;
            }
        }
        true
    }
}

/// 用户角色分配分页查询结果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserRolePage {
    pub items: Vec<UserRoleAssignment>,
    pub total: u64,
}

/// 跨应用统一身份与标准 RBAC 存储抽象，内置内存、SQL 与 Redis/Valkey 三后端。
pub trait IamStore: Send + Sync {
    /// 创建或更新角色，校验 `slug` 唯一性并单调递增 `version`。
    fn upsert_role(&self, role: IamRole) -> BoxFuture<'_, Result<IamRole, IamError>>;

    /// 按主键读取单个角色。
    fn get_role(&self, role_id: &str) -> BoxFuture<'_, Result<Option<IamRole>, IamError>>;

    /// 按唯一 `slug` 读取单个角色。
    fn get_role_by_slug(&self, slug: &str) -> BoxFuture<'_, Result<Option<IamRole>, IamError>>;

    /// 按过滤条件分页查询角色（按 `slug` 升序）。
    fn list_roles(
        &self,
        filter: RoleFilter,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'_, Result<RolePage, IamError>>;

    /// 删除角色并级联清理关联的用户绑定，返回受影响的 `(user_id, tenant_id)` 列表。
    fn delete_role(&self, role_id: &str) -> BoxFuture<'_, Result<DeletedRole, IamError>>;

    /// 为 `(user_id, tenant_id)` 绑定单个角色（幂等；返回是否新增）。
    fn assign_role(
        &self,
        user_id: &str,
        tenant_id: &str,
        role_id: &str,
    ) -> BoxFuture<'_, Result<bool, IamError>>;

    /// 解除 `(user_id, tenant_id)` 的单个角色绑定（返回是否存在并被移除）。
    fn unassign_role(
        &self,
        user_id: &str,
        tenant_id: &str,
        role_id: &str,
    ) -> BoxFuture<'_, Result<bool, IamError>>;

    /// 全量替换 `(user_id, tenant_id)` 的角色集合（校验全部角色存在，空集合视为清空）。
    fn set_user_roles(
        &self,
        user_id: &str,
        tenant_id: &str,
        role_ids: &[String],
    ) -> BoxFuture<'_, Result<Vec<String>, IamError>>;

    /// 列出 `(user_id, tenant_id)` 当前绑定的全部角色实体（按 `slug` 排序）。
    fn list_user_roles(
        &self,
        user_id: &str,
        tenant_id: &str,
    ) -> BoxFuture<'_, Result<Vec<IamRole>, IamError>>;

    /// 分页查询按 `(user_id, tenant_id)` 聚合的用户角色分配记录。
    fn list_user_role_bindings(
        &self,
        filter: UserRoleFilter,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'_, Result<UserRolePage, IamError>>;

    /// 查询绑定了指定角色的全部 `(user_id, tenant_id)` 列表。
    fn list_role_assignees(
        &self,
        role_id: &str,
    ) -> BoxFuture<'_, Result<Vec<(String, String)>, IamError>>;

    /// 撤销指定用户在全租户下的全部角色绑定，返回删除条数。
    fn revoke_user_all(&self, user_id: &str) -> BoxFuture<'_, Result<u64, IamError>>;

    /// 解析主体在指定租户与目标应用下的最终权限、角色并集及可进入应用列表。
    fn resolve_access(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> BoxFuture<'_, Result<ResolvedAccess, IamError>>;

    /// 注册或更新子应用的应用清单与权限字典。
    fn register_app(&self, manifest: AppManifest) -> BoxFuture<'_, Result<(), IamError>>;

    /// 移除已下线的子应用清单，返回是否存在并被删除。
    fn remove_app(&self, app_slug: &str) -> BoxFuture<'_, Result<bool, IamError>>;

    /// 返回当前已注册的全部子应用清单（按 `sort_order, app_slug` 排序）。
    fn list_apps(&self) -> BoxFuture<'_, Result<Vec<AppManifest>, IamError>>;
}

pub(crate) fn validate_non_empty(field: &str, value: &str) -> Result<(), IamError> {
    if value.trim().is_empty() {
        return Err(IamError::invalid(format!("{field} must not be empty")));
    }
    Ok(())
}

pub(crate) fn validate_and_normalize_role(mut role: IamRole) -> Result<IamRole, IamError> {
    role.id = role.id.trim().to_owned();
    role.slug = role.slug.trim().to_owned();
    role.name = role.name.trim().to_owned();
    validate_non_empty("id", &role.id)?;
    validate_non_empty("slug", &role.slug)?;
    validate_non_empty("name", &role.name)?;
    role.description = role
        .description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    role.permissions = role.normalized_permissions();
    Ok(role)
}

pub(crate) fn validate_manifest(manifest: &AppManifest) -> Result<(), IamError> {
    validate_non_empty("app_slug", &manifest.app_slug)?;
    if manifest.app_slug == WILDCARD_APP_SLUG {
        return Err(IamError::invalid("app_slug cannot be wildcard `*`"));
    }
    validate_non_empty("display_name", &manifest.display_name)?;
    validate_non_empty("admin_url", &manifest.admin_url)?;
    Ok(())
}

pub(crate) fn normalize_role_ids(role_ids: &[String]) -> Result<Vec<String>, IamError> {
    let mut set = BTreeSet::new();
    for raw in role_ids {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(IamError::invalid("role_id must not be empty"));
        }
        set.insert(trimmed.to_owned());
    }
    Ok(set.into_iter().collect())
}

pub(crate) fn next_version(existing: Option<u64>, requested: u64) -> u64 {
    match existing {
        Some(prev) => prev.saturating_add(1).max(requested),
        None => requested.max(1),
    }
}

/// 根据主体在目标租户下绑定的全部角色实体与已注册应用清单，自动推导最终 [`ResolvedAccess`]。
pub(crate) fn compute_resolved_access(
    user_id: &str,
    tenant_id: &str,
    app_slug: &str,
    roles: &[IamRole],
    apps: &[AppManifest],
) -> ResolvedAccess {
    let app_map: BTreeMap<&str, &AppManifest> = apps
        .iter()
        .map(|app| (app.app_slug.as_str(), app))
        .collect();
    let target_manifest = app_map.get(app_slug).copied();

    let mut is_super_admin = false;
    let mut effective_roles = BTreeSet::new();
    let mut perm_set = BTreeSet::new();
    let mut version = 0_u64;

    for role in roles {
        if role.is_super_admin {
            is_super_admin = true;
            effective_roles.insert(role.slug.clone());
            perm_set.extend(role.permissions.iter().cloned());
            version = version.saturating_add(role.version);
            continue;
        }
        let mut matched = Vec::new();
        for perm in &role.permissions {
            if is_app_permission(perm, app_slug, target_manifest) {
                matched.push(perm.clone());
            }
        }
        if !matched.is_empty() {
            effective_roles.insert(role.slug.clone());
            perm_set.extend(matched);
            version = version.saturating_add(role.version);
        }
    }

    let mut accessible_apps: Vec<AccessibleApp> = app_map
        .into_values()
        .filter(|app| {
            is_super_admin
                || roles.iter().any(|role| {
                    role.permissions
                        .iter()
                        .any(|perm| is_app_permission(perm, &app.app_slug, Some(app)))
                })
        })
        .map(AppManifest::to_accessible_app)
        .collect();
    accessible_apps.sort_by(|a, b| {
        a.sort_order
            .cmp(&b.sort_order)
            .then_with(|| a.app_slug.cmp(&b.app_slug))
    });

    ResolvedAccess {
        user_id: user_id.to_owned(),
        tenant_id: tenant_id.to_owned(),
        app_slug: app_slug.to_owned(),
        roles: effective_roles.into_iter().collect(),
        permissions: perm_set.into_iter().collect(),
        is_super_admin,
        version,
        accessible_apps,
    }
}

pub(crate) fn build_assignment(
    user_id: String,
    tenant_id: String,
    mut roles: Vec<IamRole>,
) -> UserRoleAssignment {
    roles.sort_by(|a, b| a.slug.cmp(&b.slug).then_with(|| a.id.cmp(&b.id)));
    UserRoleAssignment {
        user_id,
        tenant_id,
        role_ids: roles.iter().map(|r| r.id.clone()).collect(),
        role_slugs: roles.iter().map(|r| r.slug.clone()).collect(),
        role_names: roles.iter().map(|r| r.name.clone()).collect(),
    }
}
