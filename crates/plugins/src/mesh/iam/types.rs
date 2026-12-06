pub use crate::mesh::iam::error::IamError;
pub use crate::mesh::iam::role_types::{
    is_app_permission, matches_permission, DeletedRole, IamRole, UserRoleAssignment,
    UserRoleBinding,
};
use serde::{Deserialize, Serialize};

/// 全局通配标识（用于通配权限 `*` 与全应用匹配）。
pub const WILDCARD_APP_SLUG: &str = "*";

/// 单租户模式默认租户标识。
pub const DEFAULT_TENANT_ID: &str = "default";

/// 子应用声明的单条细粒度权限字典项。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionSpec {
    pub key: String,
    pub label: String,
    pub description: Option<String>,
}

impl PermissionSpec {
    /// 构造权限字典项。
    pub fn new(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            description: None,
        }
    }

    /// 附加人类可读的权限说明。
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }
}

/// 子应用向 Hub（总台）注册的应用清单与权限字典。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppManifest {
    pub app_slug: String,
    pub display_name: String,
    pub admin_url: String,
    pub description: Option<String>,
    pub icon: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub sort_order: i32,
    #[serde(default)]
    pub roles: Vec<String>,
    pub permissions: Vec<PermissionSpec>,
}

impl AppManifest {
    /// 构造应用清单。
    pub fn new(
        app_slug: impl Into<String>,
        display_name: impl Into<String>,
        admin_url: impl Into<String>,
    ) -> Self {
        Self {
            app_slug: app_slug.into(),
            display_name: display_name.into(),
            admin_url: admin_url.into(),
            description: None,
            icon: None,
            category: None,
            parent: None,
            sort_order: 0,
            roles: Vec::new(),
            permissions: Vec::new(),
        }
    }

    /// 设置应用简介。
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// 设置应用图标标识。
    #[must_use]
    pub fn with_icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// 设置应用所属一级分类分组（空白归一化为 `None`）。
    #[must_use]
    pub fn with_category(mut self, category: impl Into<String>) -> Self {
        let raw = category.into();
        let trimmed = raw.trim();
        self.category = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        self
    }

    /// 设置应用所属二级可折叠目录（如「MiniApp 裂变站」，空白归一化为 `None`）。
    #[must_use]
    pub fn with_parent(mut self, parent: impl Into<String>) -> Self {
        let raw = parent.into();
        let trimmed = raw.trim();
        self.parent = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        self
    }

    /// 设置切换器展示排序权重（升序，默认 `0`）。
    #[must_use]
    pub fn with_sort_order(mut self, order: i32) -> Self {
        self.sort_order = order;
        self
    }

    /// 追加推荐角色标识（仅供元数据展示）。
    #[must_use]
    pub fn with_role(mut self, role: impl Into<String>) -> Self {
        self.roles.push(role.into());
        self
    }

    /// 批量设置推荐角色列表（仅供元数据展示）。
    #[must_use]
    pub fn with_roles(mut self, roles: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.roles.extend(roles.into_iter().map(Into::into));
        self
    }

    /// 追加单条权限字典项。
    #[must_use]
    pub fn with_permission(mut self, permission: PermissionSpec) -> Self {
        self.permissions.push(permission);
        self
    }

    /// 批量追加权限字典项。
    #[must_use]
    pub fn with_permissions(
        mut self,
        permissions: impl IntoIterator<Item = PermissionSpec>,
    ) -> Self {
        self.permissions.extend(permissions);
        self
    }

    /// 直接合并一份 [`crate::mesh::iam::QuadPolicy`] 声明的全部权限字典项。
    #[must_use]
    pub fn with_policy(self, policy: &crate::mesh::iam::QuadPolicy) -> Self {
        self.with_permissions(policy.permission_specs())
    }

    /// 投影为导航侧栏可展示的 [`AccessibleApp`]。
    pub fn to_accessible_app(&self) -> AccessibleApp {
        AccessibleApp {
            app_slug: self.app_slug.clone(),
            display_name: self.display_name.clone(),
            admin_url: self.admin_url.clone(),
            description: self.description.clone(),
            icon: self.icon.clone(),
            category: self.category.clone(),
            parent: self.parent.clone(),
            sort_order: self.sort_order,
        }
    }
}

/// 当前主体有权限进入的应用摘要，可直接映射为 Fly 侧栏 `AppLink`。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessibleApp {
    pub app_slug: String,
    pub display_name: String,
    pub admin_url: String,
    pub description: Option<String>,
    pub icon: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub sort_order: i32,
}

/// 经 Hub 解析后的最终访问决策与可进入应用列表。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedAccess {
    pub user_id: String,
    pub tenant_id: String,
    pub app_slug: String,
    /// 在该应用下生效的全部角色 `slug` 集合（已去重排序）。
    #[serde(default)]
    pub roles: Vec<String>,
    /// 在该应用下生效的权限并集（含 `*`、`app:*`、`app:...`）。
    pub permissions: Vec<String>,
    pub is_super_admin: bool,
    /// 参与本次生效计算的角色版本累计值（变更可观测）。
    pub version: u64,
    pub accessible_apps: Vec<AccessibleApp>,
}

impl ResolvedAccess {
    /// 判断主体是否有权访问当前目标应用（超管或拥有 `>= 1` 项生效权限/角色）。
    pub fn has_access(&self) -> bool {
        self.is_super_admin || !self.permissions.is_empty() || !self.roles.is_empty()
    }

    /// 判断主体是否拥有指定角色（全局超管默认通过）。
    pub fn has_role(&self, role: &str) -> bool {
        !role.is_empty() && (self.is_super_admin || self.roles.iter().any(|r| r == role))
    }

    /// 判断主体是否拥有指定细粒度权限（支持超管、`*`、`prefix:*`、`prefix.*` 与精确匹配）。
    pub fn has_permission(&self, perm: &str) -> bool {
        if perm.is_empty() {
            return false;
        }
        self.is_super_admin
            || self
                .permissions
                .iter()
                .any(|grant| matches_permission(grant, perm))
    }

    /// 四元组权限查询：`"{app}:{domain}:{resource}:{action}"`。
    pub fn can_quad(&self, app: &str, domain: &str, resource: &str, action: &str) -> bool {
        if app.is_empty() || domain.is_empty() || resource.is_empty() || action.is_empty() {
            return false;
        }
        self.has_permission(&format!("{app}:{domain}:{resource}:{action}"))
    }
}

/// Hub 向在线子站广播的缓存失效通知载荷。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IamInvalidation {
    pub user_id: Option<String>,
    pub tenant_id: Option<String>,
    pub app_slug: Option<String>,
    pub reason: String,
}

impl IamInvalidation {
    /// 按 `(user_id, tenant_id)` 精准驱逐（可附带目标 `app_slug`）。
    pub fn for_user_tenant(
        user_id: impl Into<String>,
        tenant_id: impl Into<String>,
        app_slug: Option<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            user_id: Some(user_id.into()),
            tenant_id: Some(tenant_id.into()),
            app_slug,
            reason: reason.into(),
        }
    }

    /// 按 `user_id` 跨全租户驱逐（用于全局撤销/封号）。
    pub fn for_user(user_id: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            user_id: Some(user_id.into()),
            tenant_id: None,
            app_slug: None,
            reason: reason.into(),
        }
    }

    /// 驱逐目标子站全部本地权限缓存。
    pub fn all(reason: impl Into<String>) -> Self {
        Self {
            user_id: None,
            tenant_id: None,
            app_slug: None,
            reason: reason.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ResolveAccessRequest {
    pub(crate) user_id: String,
    pub(crate) tenant_id: String,
    pub(crate) app_slug: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RegisterAppAck {
    pub(crate) app_slug: String,
}
