pub use crate::mesh::iam::error::IamError;
use serde::{Deserialize, Serialize};

/// 全局通配应用标识，用于授予跨所有已注册应用的超管/通配权限。
pub const WILDCARD_APP_SLUG: &str = "*";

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

    /// 追加单个角色名。
    #[must_use]
    pub fn with_role(mut self, role: impl Into<String>) -> Self {
        self.roles.push(role.into());
        self
    }

    /// 批量设置角色列表。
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

/// 主体在指定租户与应用下的授权记录；`app_slug == "*"` 表示全局超管/通配授权。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppGrant {
    pub user_id: String,
    pub tenant_id: String,
    pub app_slug: String,
    pub role: String,
    pub permissions: Vec<String>,
    pub version: u64,
}

impl AppGrant {
    /// 构造应用级授权记录（默认版本号 `1`）。
    pub fn new(
        user_id: impl Into<String>,
        tenant_id: impl Into<String>,
        app_slug: impl Into<String>,
        role: impl Into<String>,
    ) -> Self {
        Self {
            user_id: user_id.into(),
            tenant_id: tenant_id.into(),
            app_slug: app_slug.into(),
            role: role.into(),
            permissions: Vec::new(),
            version: 1,
        }
    }

    /// 构造全局通配（`app_slug = "*"`）超管授权记录。
    pub fn wildcard(
        user_id: impl Into<String>,
        tenant_id: impl Into<String>,
        role: impl Into<String>,
    ) -> Self {
        Self::new(user_id, tenant_id, WILDCARD_APP_SLUG, role)
    }

    /// 附加细粒度权限键集合。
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
    pub role: Option<String>,
    pub permissions: Vec<String>,
    pub is_super_admin: bool,
    pub version: u64,
    pub accessible_apps: Vec<AccessibleApp>,
}

impl ResolvedAccess {
    /// 判断主体是否有权访问当前目标应用。
    pub fn has_access(&self) -> bool {
        self.is_super_admin || self.role.is_some()
    }

    /// 判断主体是否拥有指定角色（全局超管默认通过）。
    pub fn has_role(&self, role: &str) -> bool {
        self.is_super_admin || self.role.as_deref() == Some(role)
    }

    /// 判断主体是否拥有指定细粒度权限（全局超管或通配权限 `*` 默认通过）。
    pub fn has_permission(&self, perm: &str) -> bool {
        self.is_super_admin
            || self
                .permissions
                .iter()
                .any(|item| item == perm || item == WILDCARD_APP_SLUG)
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
