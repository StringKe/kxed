use crate::{LiveError, LiveResult};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// 页面的访问者。`guard` 是页面所属的用户体系，未登录时同样保留：
/// page 按整个 Viewer 比对，同一浏览器里其他 guard 的身份不能操作本页。
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Viewer {
    guard: Option<Arc<str>>,
    subject: Option<Arc<str>>,
    tenant: Option<Arc<str>>,
    auth_session: Option<Arc<str>>,
    impersonator: Option<Arc<str>>,
}

type TopicDecision = Pin<Box<dyn Future<Output = LiveResult<bool>> + Send>>;
type TopicAuthorizerFn = Arc<dyn Fn(Viewer, String) -> TopicDecision + Send + Sync>;

/// topic 订阅鉴权：给定 viewer 与目标 topic 判断是否放行，回调是 async，可以查库。
/// mount 时与每次 WebSocket connect（含重连）都调用，返回 `Err` 按拒绝处理。
#[derive(Clone)]
pub struct TopicAuthorizer(TopicAuthorizerFn);

impl TopicAuthorizer {
    pub fn new<F, Fut>(authorize: F) -> Self
    where
        F: Fn(Viewer, String) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = LiveResult<bool>> + Send + 'static,
    {
        Self(Arc::new(move |viewer, topic| {
            Box::pin(authorize(viewer, topic))
        }))
    }

    /// # Errors
    /// 回调自己的错误原样返回；调用方按拒绝处理。
    pub async fn allows(&self, viewer: &Viewer, topic: &str) -> Result<bool, LiveError> {
        (self.0)(viewer.clone(), topic.to_owned()).await
    }
}

impl Default for TopicAuthorizer {
    fn default() -> Self {
        Self::new(|viewer: Viewer, topic: String| async move {
            Ok(!topic.starts_with("private:") || viewer.is_authenticated())
        })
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
            impersonator: None,
        }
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
            .finish()
    }
}

/// 用户区与租户切换器要显示的资料。engine 不认识认证实现：宿主在 mount 里取数后经
/// `MountCtx::set_viewer_profile` 交给组件。它只决定显示什么，不能代替会话与权限检查。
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
}
