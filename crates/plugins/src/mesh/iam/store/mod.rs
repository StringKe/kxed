mod memory;
#[cfg(feature = "mesh-iam-redis")]
mod redis;
#[cfg(feature = "mesh-iam-sql")]
mod schema;
#[cfg(feature = "mesh-iam-sql")]
mod sql;
#[cfg(feature = "mesh-iam-sql")]
mod sql_query;

pub use memory::MemoryIamStore;
#[cfg(feature = "mesh-iam-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "mesh-iam-redis")))]
pub use redis::{RedisIamStore, DEFAULT_REDIS_PREFIX};
#[cfg(feature = "mesh-iam-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "mesh-iam-sql")))]
pub use schema::{iam_migrations, IAM_APPS_TABLE, IAM_GRANTS_TABLE};
#[cfg(feature = "mesh-iam-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "mesh-iam-sql")))]
pub use sql::SqlIamStore;

use crate::mesh::iam::error::IamError;
use crate::mesh::iam::types::{
    AccessibleApp, AppGrant, AppManifest, ResolvedAccess, WILDCARD_APP_SLUG,
};
use futures_util::future::BoxFuture;
use std::collections::{BTreeMap, BTreeSet};

/// 授权分页查询过滤条件（全部字段为可选 `AND` 组合）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrantFilter {
    pub user_id: Option<String>,
    pub tenant_id: Option<String>,
    pub app_slug: Option<String>,
    pub search: Option<String>,
}

impl GrantFilter {
    pub(crate) fn matches(&self, grant: &AppGrant) -> bool {
        if let Some(uid) = self.user_id.as_deref().filter(|s| !s.is_empty()) {
            if grant.user_id != uid {
                return false;
            }
        }
        if let Some(tid) = self.tenant_id.as_deref().filter(|s| !s.is_empty()) {
            if grant.tenant_id != tid {
                return false;
            }
        }
        if let Some(slug) = self.app_slug.as_deref().filter(|s| !s.is_empty()) {
            if grant.app_slug != slug {
                return false;
            }
        }
        if let Some(q) = self.search.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let needle = q.to_ascii_lowercase();
            let hit = grant.user_id.to_ascii_lowercase().contains(&needle)
                || grant.tenant_id.to_ascii_lowercase().contains(&needle)
                || grant.app_slug.to_ascii_lowercase().contains(&needle)
                || grant.role.to_ascii_lowercase().contains(&needle);
            if !hit {
                return false;
            }
        }
        true
    }
}

/// 授权分页查询结果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrantPage {
    pub items: Vec<AppGrant>,
    pub total: u64,
}

/// 跨应用统一身份与权限存储抽象，默认提供内存实现，可选启用 SQL 与 Redis/Valkey 后端。
pub trait IamStore: Send + Sync {
    /// 写入或更新一条授权记录，自动单调递增 `version` 并返回落库后的记录。
    fn upsert_grant(&self, grant: AppGrant) -> BoxFuture<'_, Result<AppGrant, IamError>>;

    /// 撤销指定 `(user_id, tenant_id, app_slug)` 的授权记录，返回是否存在并被删除。
    fn revoke_grant(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> BoxFuture<'_, Result<bool, IamError>>;

    /// 撤销指定用户在全部租户与全部应用下的授权记录，返回删除条数。
    fn revoke_user_all(&self, user_id: &str) -> BoxFuture<'_, Result<u64, IamError>>;

    /// 列出指定主体在某租户下的全部授权记录（按 `app_slug` 排序）。
    fn list_user_grants(
        &self,
        user_id: &str,
        tenant_id: &str,
    ) -> BoxFuture<'_, Result<Vec<AppGrant>, IamError>>;

    /// 按过滤条件分页查询全部授权记录（按 `(user_id, tenant_id, app_slug)` 升序）。
    fn list_grants(
        &self,
        filter: GrantFilter,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'_, Result<GrantPage, IamError>>;

    /// 按主键读取单条授权记录。
    fn get_grant(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> BoxFuture<'_, Result<Option<AppGrant>, IamError>>;

    /// 解析主体在指定租户与目标应用下的最终权限及可进入的应用列表。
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

    /// 返回当前已注册的全部子应用清单（按 `app_slug` 排序）。
    fn list_apps(&self) -> BoxFuture<'_, Result<Vec<AppManifest>, IamError>>;
}

pub(crate) fn validate_non_empty(field: &str, value: &str) -> Result<(), IamError> {
    if value.trim().is_empty() {
        return Err(IamError::invalid(format!("{field} must not be empty")));
    }
    Ok(())
}

pub(crate) fn validate_grant(grant: &AppGrant) -> Result<(), IamError> {
    validate_non_empty("user_id", &grant.user_id)?;
    validate_non_empty("tenant_id", &grant.tenant_id)?;
    validate_non_empty("app_slug", &grant.app_slug)?;
    validate_non_empty("role", &grant.role)?;
    Ok(())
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

pub(crate) fn next_version(existing: Option<u64>, requested: u64) -> u64 {
    match existing {
        Some(prev) => prev.saturating_add(1).max(requested),
        None => requested.max(1),
    }
}

/// 根据主体在目标租户下的授权集与全部已注册应用清单，计算最终 [`ResolvedAccess`]。
pub(crate) fn compute_resolved_access(
    user_id: &str,
    tenant_id: &str,
    app_slug: &str,
    grants: &[AppGrant],
    apps: &[AppManifest],
) -> ResolvedAccess {
    let wildcard_grant = grants.iter().find(|g| g.app_slug == WILDCARD_APP_SLUG);
    let app_grant = grants.iter().find(|g| g.app_slug == app_slug);
    let is_super_admin = wildcard_grant.is_some();

    let role = app_grant.or(wildcard_grant).map(|grant| grant.role.clone());

    let mut perm_set = BTreeSet::new();
    if let Some(grant) = wildcard_grant {
        perm_set.extend(grant.permissions.iter().cloned());
    }
    if let Some(grant) = app_grant {
        perm_set.extend(grant.permissions.iter().cloned());
    }

    let version = [wildcard_grant, app_grant]
        .into_iter()
        .flatten()
        .map(|grant| grant.version)
        .max()
        .unwrap_or(0);

    let granted_apps: BTreeSet<&str> = grants.iter().map(|g| g.app_slug.as_str()).collect();
    let app_map: BTreeMap<&str, &AppManifest> = apps
        .iter()
        .map(|app| (app.app_slug.as_str(), app))
        .collect();

    let mut accessible_apps: Vec<AccessibleApp> = app_map
        .into_values()
        .filter(|app| is_super_admin || granted_apps.contains(app.app_slug.as_str()))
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
        role,
        permissions: perm_set.into_iter().collect(),
        is_super_admin,
        version,
        accessible_apps,
    }
}
