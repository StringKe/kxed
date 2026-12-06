use crate::mesh::iam::types::{AppManifest, WILDCARD_APP_SLUG};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// 一等角色实体：包含可跨应用的权限集合与超管标记，不强绑单一应用。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IamRole {
    pub id: String,
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub is_super_admin: bool,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub version: u64,
}

impl IamRole {
    /// 构造标准角色（默认 `id == slug`、版本号 `1`）。
    pub fn new(slug: impl Into<String>, name: impl Into<String>) -> Self {
        let slug = slug.into();
        Self {
            id: slug.clone(),
            slug,
            name: name.into(),
            description: None,
            is_super_admin: false,
            permissions: Vec::new(),
            version: 1,
        }
    }

    /// 构造全局超级管理员角色。
    pub fn super_admin(slug: impl Into<String>, name: impl Into<String>) -> Self {
        Self::new(slug, name).with_super_admin(true)
    }

    /// 显式指定角色主键 ID。
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    /// 附加角色说明。
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        let raw = description.into();
        let trimmed = raw.trim();
        self.description = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        self
    }

    /// 设置是否为全局超级管理员角色。
    #[must_use]
    pub fn with_super_admin(mut self, is_super_admin: bool) -> Self {
        self.is_super_admin = is_super_admin;
        self
    }

    /// 追加单条权限键（如 `billing:invoice:refund`、`billing:*`、`*`）。
    #[must_use]
    pub fn with_permission(mut self, permission: impl Into<String>) -> Self {
        self.permissions.push(permission.into());
        self
    }

    /// 批量追加权限键。
    #[must_use]
    pub fn with_permissions(
        mut self,
        permissions: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.permissions
            .extend(permissions.into_iter().map(Into::into));
        self
    }

    /// 指定初始或目标版本号。
    #[must_use]
    pub fn with_version(mut self, version: u64) -> Self {
        self.version = version;
        self
    }

    /// 归一化权限列表（去首尾空白、去重、字典序稳定排列）。
    pub fn normalized_permissions(&self) -> Vec<String> {
        let set: BTreeSet<String> = self
            .permissions
            .iter()
            .map(|p| p.trim())
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect();
        set.into_iter().collect()
    }
}

/// 用户与角色的多对多绑定主键 `(user_id, tenant_id, role_id)`。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserRoleBinding {
    pub user_id: String,
    pub tenant_id: String,
    pub role_id: String,
}

/// 按 `(user_id, tenant_id)` 聚合的用户已分配角色视图，供管理端与用户页直接展示编辑。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserRoleAssignment {
    pub user_id: String,
    pub tenant_id: String,
    pub role_ids: Vec<String>,
    pub role_slugs: Vec<String>,
    pub role_names: Vec<String>,
}

/// 删除角色的结果摘要：包含角色是否存在以及受影响的 `(user_id, tenant_id)` 列表。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeletedRole {
    pub existed: bool,
    pub affected_users: Vec<(String, String)>,
}

/// 权限匹配规则（与 `ViewerGrants::can` 对齐）：`*` 匹配任意非空权限，`prefix:*`/`prefix.*` 前缀分层通配，其余精确匹配。
pub fn matches_permission(grant: &str, permission: &str) -> bool {
    if grant.is_empty() || permission.is_empty() {
        return false;
    }
    if grant == WILDCARD_APP_SLUG {
        return true;
    }
    if let Some(prefix) = grant.strip_suffix(".*") {
        return !prefix.is_empty()
            && permission.len() > prefix.len() + 1
            && permission.starts_with(prefix)
            && permission.as_bytes()[prefix.len()] == b'.';
    }
    if let Some(prefix) = grant.strip_suffix(":*") {
        return !prefix.is_empty()
            && permission.len() > prefix.len() + 1
            && permission.starts_with(prefix)
            && permission.as_bytes()[prefix.len()] == b':';
    }
    grant == permission
}

/// 判断单条权限键是否归属指定 `app_slug`。
pub fn is_app_permission(
    perm: &str,
    app_slug: &str,
    manifest: Option<&AppManifest>,
) -> bool {
    if perm.is_empty() || app_slug.is_empty() {
        return false;
    }
    if perm == WILDCARD_APP_SLUG {
        return true;
    }
    if perm.len() > app_slug.len() + 1 && perm.starts_with(app_slug) {
        let sep = perm.as_bytes()[app_slug.len()];
        if sep == b':' || sep == b'.' {
            return true;
        }
    }
    manifest.is_some_and(|m| m.permissions.iter().any(|spec| spec.key == perm))
}
