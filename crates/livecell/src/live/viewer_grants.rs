use std::sync::Arc;

/// 经宿主验签后注入 [`super::Viewer`] 的不可变角色与权限快照，供 `ResourceContract::access()` 直接查询。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewerGrants {
    roles: Arc<[Arc<str>]>,
    permissions: Arc<[Arc<str>]>,
    is_super_admin: bool,
}

impl ViewerGrants {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_roles(mut self, roles: impl IntoIterator<Item = impl Into<Arc<str>>>) -> Self {
        let mut next: Vec<Arc<str>> = self.roles.iter().cloned().collect();
        for role in roles {
            let role = role.into();
            if !role.is_empty() && !next.iter().any(|existing| existing == &role) {
                next.push(role);
            }
        }
        self.roles = Arc::from(next);
        self
    }

    pub fn with_role(self, role: impl Into<Arc<str>>) -> Self {
        self.with_roles(std::iter::once(role))
    }

    pub fn with_permissions(
        mut self,
        permissions: impl IntoIterator<Item = impl Into<Arc<str>>>,
    ) -> Self {
        let mut next: Vec<Arc<str>> = self.permissions.iter().cloned().collect();
        for perm in permissions {
            let perm = perm.into();
            if !perm.is_empty() && !next.iter().any(|existing| existing == &perm) {
                next.push(perm);
            }
        }
        self.permissions = Arc::from(next);
        self
    }

    pub fn with_permission(self, permission: impl Into<Arc<str>>) -> Self {
        self.with_permissions(std::iter::once(permission))
    }

    pub fn with_super_admin(mut self, enabled: bool) -> Self {
        self.is_super_admin = enabled;
        self
    }

    pub fn roles(&self) -> &[Arc<str>] {
        &self.roles
    }

    pub fn permissions(&self) -> &[Arc<str>] {
        &self.permissions
    }

    pub fn is_super_admin(&self) -> bool {
        self.is_super_admin
    }

    pub fn is_empty(&self) -> bool {
        !self.is_super_admin && self.roles.is_empty() && self.permissions.is_empty()
    }

    pub fn has_role(&self, role: &str) -> bool {
        !role.is_empty() && self.roles.iter().any(|owned| owned.as_ref() == role)
    }

    pub fn has_any_role(&self, roles: &[&str]) -> bool {
        roles.iter().any(|role| self.has_role(role))
    }

    /// 判断是否拥有指定权限：超管、`*`、或以 `.*` / `:*` 结尾的前缀通配均放行。
    pub fn can(&self, permission: &str) -> bool {
        if permission.is_empty() {
            return false;
        }
        if self.is_super_admin {
            return true;
        }
        self.permissions
            .iter()
            .any(|grant| matches_viewer_permission(grant, permission))
    }

    /// 四元组权限查询：归一化为 `"{app}:{domain}:{resource}:{action}"` 并复用通配规则。
    pub fn can_quad(&self, app: &str, domain: &str, resource: &str, action: &str) -> bool {
        if app.is_empty() || domain.is_empty() || resource.is_empty() || action.is_empty() {
            return false;
        }
        let quad = format!("{app}:{domain}:{resource}:{action}");
        self.can(&quad)
    }
}

/// 权限匹配规则：`*` 匹配任意非空权限，`prefix.*` / `prefix:*` 做前缀分层通配，其余精确匹配。
pub fn matches_viewer_permission(grant: &str, permission: &str) -> bool {
    if grant.is_empty() || permission.is_empty() {
        return false;
    }
    if grant == "*" {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_matching_supports_dot_and_colon_without_prefix_confusion() {
        assert!(matches_viewer_permission("*", "anything"));
        assert!(!matches_viewer_permission("*", ""));
        assert!(matches_viewer_permission("user.*", "user.add"));
        assert!(matches_viewer_permission("user.*", "user.profile.edit"));
        assert!(!matches_viewer_permission("user.*", "user"));
        assert!(!matches_viewer_permission("user.*", "user."));
        assert!(!matches_viewer_permission("user.*", "username.add"));

        assert!(matches_viewer_permission(
            "orders:*",
            "orders:billing:invoice:read"
        ));
        assert!(matches_viewer_permission(
            "orders:billing:*",
            "orders:billing:invoice:read"
        ));
        assert!(!matches_viewer_permission("orders:*", "orders"));
        assert!(!matches_viewer_permission("orders:*", "orders:"));
        assert!(!matches_viewer_permission(
            "orders:*",
            "orders_v2:billing:invoice:read"
        ));
    }

    #[test]
    fn grants_answers_roles_permissions_quad_and_super_admin() {
        let grants = ViewerGrants::new()
            .with_roles(["editor", "editor", ""])
            .with_permissions(["orders:billing:*", "reports.view"]);
        assert_eq!(grants.roles().len(), 1);
        assert!(grants.has_role("editor"));
        assert!(grants.has_any_role(&["admin", "editor"]));
        assert!(!grants.has_role("admin"));
        assert!(grants.can("reports.view"));
        assert!(!grants.can("reports.edit"));
        assert!(grants.can_quad("orders", "billing", "invoice", "update"));
        assert!(!grants.can_quad("orders", "shipping", "parcel", "update"));
        assert!(!grants.can_quad("", "billing", "invoice", "update"));

        let super_admin = ViewerGrants::new().with_super_admin(true);
        assert!(super_admin.is_super_admin());
        assert!(super_admin.can("any.perm"));
        assert!(super_admin.can_quad("a", "b", "c", "d"));
        assert!(!super_admin.has_role("admin"));
    }
}
