use std::sync::{Arc, OnceLock};

/// 页面的访问者。`guard` 是页面所属的用户体系，未登录时同样保留：
/// page 按整个 Viewer 比对，同一浏览器里其他 guard 的身份不能操作本页。
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Viewer {
    guard: Option<Arc<str>>,
    subject: Option<Arc<str>>,
    tenant: Option<Arc<str>>,
    auth_session: Option<Arc<str>>,
}

/// topic 订阅鉴权回调：给定 viewer 与目标 topic，判断是否放行。
type TopicAuthorizerFn = Arc<dyn Fn(&Viewer, &str) -> bool + Send + Sync>;

#[derive(Clone)]
pub struct TopicAuthorizer(TopicAuthorizerFn);

impl TopicAuthorizer {
    pub fn new(authorize: impl Fn(&Viewer, &str) -> bool + Send + Sync + 'static) -> Self {
        Self(Arc::new(authorize))
    }

    pub fn authorize(&self, viewer: &Viewer, topic: &str) -> bool {
        (self.0)(viewer, topic)
    }
}

impl Default for TopicAuthorizer {
    fn default() -> Self {
        Self::new(|viewer, topic| !topic.starts_with("private:") || viewer.is_authenticated())
    }
}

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
        }
    }

    pub fn with_guard(mut self, guard: impl Into<Arc<str>>) -> Self {
        self.guard = Some(guard.into());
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

    pub fn is_authenticated(&self) -> bool {
        self.subject.is_some()
    }

    /// chrome 需要的展示资料。没有宿主来源时返回空值：profile 只决定显示什么，
    /// 授权依据可信身份与当前策略，不能以展示资料代替会话和权限检查。
    pub fn profile(&self) -> ViewerProfile {
        match VIEWER_PROFILE_SOURCE.get() {
            Some(source) => source.profile(self),
            None => ViewerProfile::default(),
        }
    }

    pub fn preferred_locale(&self) -> Option<String> {
        VIEWER_PROFILE_SOURCE.get()?.locale(self)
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
            .finish()
    }
}

/// 用户区与租户切换器要显示的资料。engine 与 schema 层都不认识认证实现，
/// 由宿主在 assembly 里安装一个来源反向注入，方向与 `TaskRouteAdapter` 相同。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewerProfile {
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    pub roles: Vec<String>,
    pub tenants: Vec<ViewerTenant>,
}

impl ViewerProfile {
    pub fn is_empty(&self) -> bool {
        self.display_name.is_none()
            && self.avatar_url.is_none()
            && self.roles.is_empty()
            && self.tenants.is_empty()
    }

    pub fn has_role(&self, role: &str) -> bool {
        self.roles.iter().any(|owned| owned == role)
    }

    pub fn current_tenant(&self) -> Option<&ViewerTenant> {
        self.tenants.iter().find(|tenant| tenant.current)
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

    pub fn current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }
}

/// 宿主实现这个 trait 把认证结果翻译成 chrome 资料。render 是同步的，
/// 实现必须同步返回，需要查库就在宿主侧缓存，不要在这里阻塞渲染。
pub trait ViewerProfileSource: Send + Sync + 'static {
    fn profile(&self, viewer: &Viewer) -> ViewerProfile;

    /// 账户保存的界面语言（BCP 47 标签），参与 locale 协商，排在 `kxed_locale` cookie 之后。
    fn locale(&self, _viewer: &Viewer) -> Option<String> {
        None
    }
}

static VIEWER_PROFILE_SOURCE: OnceLock<Arc<dyn ViewerProfileSource>> = OnceLock::new();

/// 进程级安装入口。跨进程转发会按 subject 与 tenant 重建 `Viewer`，
/// 来源挂在进程上而不是挂在值上，owner 节点渲染时才拿得到同一份资料。
/// 已安装时返回 `false` 而不是 panic：资料缺失只影响 chrome 显示。
pub fn install_viewer_profile_source(source: Arc<dyn ViewerProfileSource>) -> bool {
    VIEWER_PROFILE_SOURCE.set(source).is_ok()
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

    struct Directory;

    impl ViewerProfileSource for Directory {
        fn profile(&self, viewer: &Viewer) -> ViewerProfile {
            match viewer.subject() {
                Some(subject) => ViewerProfile {
                    display_name: Some(subject.to_uppercase()),
                    avatar_url: None,
                    roles: vec!["admin".to_string()],
                    tenants: vec![
                        ViewerTenant::new("acme", "Acme").current(true),
                        ViewerTenant::new("globex", "Globex"),
                    ],
                },
                None => ViewerProfile::default(),
            }
        }
    }

    #[test]
    fn empty_profile_reports_no_identity_and_no_tenant() {
        let profile = ViewerProfile::default();
        assert!(profile.is_empty());
        assert!(!profile.has_role("admin"));
        assert_eq!(profile.current_tenant(), None);
    }

    #[test]
    fn source_maps_viewer_identity_to_chrome_material() {
        let profile = Directory.profile(&Viewer::authenticated("ada"));
        assert_eq!(profile.display_name.as_deref(), Some("ADA"));
        assert!(profile.has_role("admin"));
        assert_eq!(
            profile.current_tenant().map(|tenant| tenant.id.as_str()),
            Some("acme")
        );
        assert!(Directory.profile(&Viewer::anonymous()).is_empty());
    }

    /// 全局安装只发生一次，第二次必须被拒绝且不改变已生效的来源。
    /// 断言集中在一个测试里：`Viewer::profile()` 读的是进程状态，拆开会互相干扰。
    #[test]
    fn installed_source_answers_viewer_profile_and_rejects_a_second_install() {
        assert!(install_viewer_profile_source(Arc::new(Directory)));
        assert!(!install_viewer_profile_source(Arc::new(Directory)));
        let profile = Viewer::authenticated("ada").with_tenant("acme").profile();
        assert_eq!(profile.display_name.as_deref(), Some("ADA"));
        assert!(Viewer::anonymous().profile().is_empty());
    }
}
