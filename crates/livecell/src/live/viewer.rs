use super::viewer_grants::ViewerGrants;
use std::net::IpAddr;
use std::sync::Arc;

/// 页面的访问者。`guard` 是页面所属的用户体系，未登录时同样保留：
/// page 按整个 Viewer 比对，同一浏览器里其他 guard 的身份不能操作本页。
#[derive(Clone, Default)]
pub struct Viewer {
    guard: Option<Arc<str>>,
    subject: Option<Arc<str>>,
    tenant: Option<Arc<str>>,
    auth_session: Option<Arc<str>>,
    impersonator: Option<Arc<str>>,
    /// 连接元信息，不参与比对：同一页面换了网络仍属于同一访问者。匿名调用按它限流。
    client_ip: Option<IpAddr>,
    /// 当前请求的无端口主机名与协议，不参与比对；用于多 Host 场景下展开侧栏应用链接中的 `{host}` / `{scheme}`。
    request_host: Option<Arc<str>>,
    request_scheme: Option<Arc<str>>,
    /// 经宿主验签后注入的不可变角色与权限快照；不参与页面身份比对（避免权限刷新误触发 403 重载）。
    grants: Option<Arc<ViewerGrants>>,
}

impl PartialEq for Viewer {
    fn eq(&self, other: &Self) -> bool {
        let key = |viewer: &Self| {
            (
                viewer.guard.clone(),
                viewer.subject.clone(),
                viewer.tenant.clone(),
                viewer.auth_session.clone(),
                viewer.impersonator.clone(),
            )
        };
        key(self) == key(other)
    }
}

impl Eq for Viewer {}

impl Viewer {
    pub fn anonymous() -> Self {
        Self::default()
    }

    pub fn authenticated(subject: impl Into<Arc<str>>) -> Self {
        Self {
            guard: None,
            subject: Some(subject.into()),
            tenant: None,
            auth_session: None,
            impersonator: None,
            client_ip: None,
            request_host: None,
            request_scheme: None,
            grants: None,
        }
    }

    pub fn with_client_ip(mut self, client_ip: Option<IpAddr>) -> Self {
        self.client_ip = client_ip;
        self
    }

    pub fn client_ip(&self) -> Option<IpAddr> {
        self.client_ip
    }

    /// 记录当前请求的无端口主机名（用于多 Host 场景展开 `{host}` 应用链接，不参与身份比对）。
    pub fn with_request_host(mut self, host: impl Into<Arc<str>>) -> Self {
        self.request_host = Some(host.into());
        self
    }

    pub fn request_host(&self) -> Option<&str> {
        self.request_host.as_deref()
    }

    /// 记录当前请求的协议（`http` 或 `https`，不参与身份比对）。
    pub fn with_request_scheme(mut self, scheme: impl Into<Arc<str>>) -> Self {
        self.request_scheme = Some(scheme.into());
        self
    }

    pub fn request_scheme(&self) -> Option<&str> {
        self.request_scheme.as_deref()
    }

    /// guard 名只作比对标签，不按 `GuardName` 规则校验：Viewer 由宿主从已认证身份构造，engine 不依赖 kxed-core。
    pub fn with_guard(mut self, guard: impl AsRef<str>) -> Self {
        self.guard = Some(Arc::from(guard.as_ref()));
        self
    }

    pub fn guard(&self) -> Option<&str> {
        self.guard.as_deref()
    }

    pub fn with_tenant(mut self, tenant: impl Into<Arc<str>>) -> Self {
        self.tenant = Some(tenant.into());
        self
    }

    pub fn subject(&self) -> Option<&str> {
        self.subject.as_deref()
    }

    pub fn tenant(&self) -> Option<&str> {
        self.tenant.as_deref()
    }

    pub fn with_auth_session(mut self, session: impl Into<Arc<str>>) -> Self {
        self.auth_session = Some(session.into());
        self
    }

    pub fn auth_session(&self) -> Option<&str> {
        self.auth_session.as_deref()
    }

    /// 模拟登录时真实操作者在同一 guard 下的 subject；页面写入的审计操作者取它，页头据此提示正在以别人的身份操作。
    pub fn with_impersonator(mut self, subject: impl Into<Arc<str>>) -> Self {
        self.impersonator = Some(subject.into());
        self
    }

    pub fn impersonator(&self) -> Option<&str> {
        self.impersonator.as_deref()
    }

    pub fn is_authenticated(&self) -> bool {
        self.subject.is_some()
    }

    /// 注入经宿主验签后的不可变角色与权限快照；不改变页面身份比对语义。
    pub fn with_grants(mut self, grants: ViewerGrants) -> Self {
        self.grants = (!grants.is_empty()).then(|| Arc::new(grants));
        self
    }

    pub fn grants(&self) -> Option<&ViewerGrants> {
        self.is_authenticated()
            .then_some(self.grants.as_deref())
            .flatten()
    }

    pub fn roles(&self) -> &[Arc<str>] {
        self.grants().map(ViewerGrants::roles).unwrap_or(&[])
    }

    pub fn permissions(&self) -> &[Arc<str>] {
        self.grants().map(ViewerGrants::permissions).unwrap_or(&[])
    }

    pub fn is_super_admin(&self) -> bool {
        self.grants().is_some_and(ViewerGrants::is_super_admin)
    }

    pub fn has_role(&self, role: &str) -> bool {
        self.grants().is_some_and(|grants| grants.has_role(role))
    }

    pub fn has_any_role(&self, roles: &[&str]) -> bool {
        self.grants()
            .is_some_and(|grants| grants.has_any_role(roles))
    }

    pub fn can(&self, permission: &str) -> bool {
        self.grants().is_some_and(|grants| grants.can(permission))
    }

    pub fn can_quad(&self, app: &str, domain: &str, resource: &str, action: &str) -> bool {
        self.grants()
            .is_some_and(|grants| grants.can_quad(app, domain, resource, action))
    }
}

impl std::fmt::Debug for Viewer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Viewer")
            .field("guard", &self.guard)
            .field("subject", &self.subject)
            .field("tenant", &self.tenant)
            .field(
                "auth_session",
                &self.auth_session.as_ref().map(|_| "[REDACTED]"),
            )
            .field("impersonator", &self.impersonator)
            .field("grants", &self.grants)
            .finish()
    }
}

/// 用户区与租户切换器要显示的资料。engine 不认识认证实现：宿主在 mount 里取数后经 `MountCtx::set_viewer_profile` 交给组件。它只决定显示什么，不能代替会话与权限检查。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewerProfile {
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    pub roles: Vec<String>,
    /// 顶栏切换器要列的成员租户，宿主可以只给出一部分（Fly 给当前租户与另外至多 `MENU_TENANT_LIMIT + 1` 个）；
    /// 全部成员租户由账户 service 给出，不从这里读。
    pub menu_tenants: Vec<ViewerTenant>,
}

impl ViewerProfile {
    pub fn is_empty(&self) -> bool {
        self.display_name.is_none()
            && self.avatar_url.is_none()
            && self.roles.is_empty()
            && self.menu_tenants.is_empty()
    }

    pub fn has_role(&self, role: &str) -> bool {
        self.roles.iter().any(|owned| owned == role)
    }

    pub fn current_tenant(&self) -> Option<&ViewerTenant> {
        self.menu_tenants.iter().find(|tenant| tenant.current)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewerTenant {
    pub id: String,
    pub name: String,
    pub current: bool,
}

impl ViewerTenant {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            current: false,
        }
    }

    pub fn with_current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotated_authentication_sessions_are_distinct_and_debug_is_redacted() {
        let original = Viewer::authenticated("alice")
            .with_tenant("alpha")
            .with_auth_session("secret-one");
        let rotated = original.clone().with_auth_session("secret-two");
        assert_ne!(original, rotated);
        assert_eq!(rotated.auth_session(), Some("secret-two"));
        assert!(!format!("{rotated:?}").contains("secret-two"));
    }

    #[test]
    fn guard_distinguishes_viewers_even_when_anonymous() {
        let user = Viewer::authenticated("7").with_guard("user");
        assert_ne!(user, Viewer::authenticated("7").with_guard("admin"));
        assert_eq!(user.guard(), Some("user"));
        assert_ne!(Viewer::anonymous().with_guard("admin"), Viewer::anonymous());
        assert!(!Viewer::anonymous().with_guard("admin").is_authenticated());
    }

    #[test]
    fn empty_profile_reports_no_identity_and_no_tenant() {
        let profile = ViewerProfile::default();
        assert!(profile.is_empty());
        assert!(!profile.has_role("admin"));
        assert_eq!(profile.current_tenant(), None);
    }

    #[test]
    fn profile_answers_role_and_current_tenant() {
        let profile = ViewerProfile {
            display_name: Some("Ada".to_string()),
            avatar_url: None,
            roles: vec!["admin".to_string()],
            menu_tenants: vec![
                ViewerTenant::new("acme", "Acme").with_current(true),
                ViewerTenant::new("globex", "Globex"),
            ],
        };
        assert!(!profile.is_empty());
        assert!(profile.has_role("admin"));
        assert_eq!(
            profile.current_tenant().map(|tenant| tenant.id.as_str()),
            Some("acme")
        );
    }

    #[test]
    fn viewer_grants_do_not_affect_identity_equality_and_anonymous_never_passes() {
        let base = Viewer::authenticated("alice").with_guard("admin");
        let enriched = base.clone().with_grants(
            ViewerGrants::new()
                .with_role("operator")
                .with_permission("orders:billing:*"),
        );
        assert_eq!(base, enriched);
        assert!(enriched.has_role("operator"));
        assert!(enriched.can("orders:billing:invoice:read"));
        assert!(enriched.can_quad("orders", "billing", "invoice", "read"));
        assert!(!enriched.can_quad("orders", "shipping", "parcel", "read"));

        let anon = Viewer::anonymous().with_guard("admin").with_grants(
            ViewerGrants::new()
                .with_super_admin(true)
                .with_role("admin"),
        );
        assert!(!anon.is_super_admin());
        assert!(!anon.has_role("admin"));
        assert!(!anon.can("anything"));
        assert!(!anon.can_quad("a", "b", "c", "d"));
    }
}
