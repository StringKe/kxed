use kxed_core::auth::{
    AttrValue, AuthContext, Authorizer, AuthzDecision, AuthzError, AuthzRequest, ColumnMapping,
    EntityUid, FilterPlan, FilterRequest, PrincipalUid,
};
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::Arc;

/// 页面的访问者：纯 `kxed_core::auth` 调用方载体，携带轻量主体标识、`AuthContext` 与 `Authorizer` 句柄。
/// page 按身份字段比对，同一浏览器里其他 guard 的身份不能操作本页。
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
    /// 强类型主体标识（显式注入优先，缺省由 `(guard, subject)` 派生）。
    principal: Option<PrincipalUid>,
    /// 请求安全上下文（不参与页面身份比对）。
    auth_context: Option<Arc<AuthContext>>,
    /// 进程内唯一 `Authorizer` 句柄（不参与页面身份比对）。
    authorizer: Option<Arc<dyn Authorizer>>,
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
                viewer.principal(),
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
            subject: Some(subject.into()),
            ..Self::default()
        }
    }

    /// 以强类型 Cedar [`PrincipalUid`] 构造已认证的 [`Viewer`]。
    pub fn from_principal(principal: PrincipalUid) -> Self {
        let guard = Arc::from(principal.entity_type());
        let subject = Arc::from(principal.id());
        Self {
            guard: Some(guard),
            subject: Some(subject),
            principal: Some(principal),
            ..Self::default()
        }
    }

    pub fn with_principal(mut self, principal: PrincipalUid) -> Self {
        if self.guard.is_none() {
            self.guard = Some(Arc::from(principal.entity_type()));
        }
        if self.subject.is_none() {
            self.subject = Some(Arc::from(principal.id()));
        }
        self.principal = Some(principal);
        self
    }

    pub fn principal(&self) -> Option<PrincipalUid> {
        if let Some(principal) = &self.principal {
            return Some(principal.clone());
        }
        let subject = self.subject.as_deref()?;
        let entity_type = self.guard.as_deref().unwrap_or("User");
        PrincipalUid::new(entity_type, subject).ok()
    }

    pub fn with_auth_context(mut self, context: AuthContext) -> Self {
        if self.tenant.is_none() {
            if let Some(tenant) = &context.tenant {
                self.tenant = Some(Arc::from(tenant.as_str()));
            }
        }
        if self.client_ip.is_none() {
            self.client_ip = context.client_ip;
        }
        if self.impersonator.is_none() {
            if let Some(impersonator) = &context.impersonator {
                self.impersonator = Some(Arc::from(impersonator.id()));
            }
        }
        self.auth_context = Some(Arc::new(context));
        self
    }

    pub fn auth_context(&self) -> AuthContext {
        let mut ctx = self
            .auth_context
            .as_deref()
            .cloned()
            .unwrap_or_default();
        if ctx.tenant.is_none() {
            ctx.tenant = self.tenant.as_deref().map(str::to_owned);
        }
        if ctx.client_ip.is_none() {
            ctx.client_ip = self.client_ip;
        }
        if ctx.impersonator.is_none() {
            if let Some(imp) = self.impersonator.as_deref() {
                let entity_type = self.guard.as_deref().unwrap_or("User");
                ctx.impersonator = PrincipalUid::new(entity_type, imp).ok();
            }
        }
        ctx
    }

    pub fn with_authorizer(mut self, authorizer: Arc<dyn Authorizer>) -> Self {
        self.authorizer = Some(authorizer);
        self
    }

    pub fn authorizer(&self) -> Option<&Arc<dyn Authorizer>> {
        self.authorizer.as_ref()
    }

    /// 通过挂载在 `Viewer` 上的 `Authorizer` 执行单条动作判定（fail-closed）。
    pub async fn inspect_action(
        &self,
        action: impl Into<String>,
        resource: Option<EntityUid>,
        resource_attrs: BTreeMap<String, AttrValue>,
    ) -> Result<AuthzDecision, AuthzError> {
        let principal = self.principal().ok_or(AuthzError::Unauthenticated)?;
        let authorizer = self
            .authorizer
            .as_ref()
            .ok_or(AuthzError::AuthorizerNotRegistered)?;
        let mut request = AuthzRequest::new(principal, action).with_context(self.auth_context());
        if let Some(uid) = resource {
            request = request.with_resource(uid, resource_attrs);
        }
        let decision = authorizer.inspect(&request).await?;
        Ok(decision.enforce_fail_closed())
    }

    /// 便捷布尔判定：未认证或未注册 `Authorizer` 时一律返回 `Ok(false)`（fail-closed）；引擎不可用时向上传播错误。
    pub async fn can_action(&self, action: impl Into<String>) -> Result<bool, AuthzError> {
        match self.inspect_action(action, None, BTreeMap::new()).await {
            Ok(decision) => Ok(decision.is_allowed()),
            Err(AuthzError::Unauthenticated | AuthzError::AuthorizerNotRegistered) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// 为列表/查询生成三态 [`FilterPlan`]，供资源层下推至 SQL 查询。
    pub async fn plan_filter(
        &self,
        action: impl Into<String>,
        resource_type: impl Into<String>,
        column_mappings: Vec<ColumnMapping>,
    ) -> Result<FilterPlan, AuthzError> {
        let principal = self.principal().ok_or(AuthzError::Unauthenticated)?;
        let authorizer = self
            .authorizer
            .as_ref()
            .ok_or(AuthzError::AuthorizerNotRegistered)?;
        let request = FilterRequest::new(
            principal,
            action,
            resource_type,
            column_mappings,
            self.auth_context(),
        );
        authorizer.plan_filter(&request).await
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
        self.subject.is_some() || self.principal.is_some()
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
            .field("principal", &self.principal)
            .field("has_authorizer", &self.authorizer.is_some())
            .finish()
    }
}

/// 用户区与租户切换器要显示的资料。宿主在 mount 里取数后经 `MountCtx::set_viewer_profile` 交给组件。它只决定显示什么，不能代替会话与权限检查。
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
    use kxed_core::auth::{BoxFuture, DenyReason};

    struct StaticAuthorizer(bool);

    impl Authorizer for StaticAuthorizer {
        fn inspect<'a>(
            &'a self,
            _req: &'a AuthzRequest,
        ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
            let allowed = self.0;
            Box::pin(async move {
                if allowed {
                    Ok(AuthzDecision::allow(vec!["allow".to_owned()], 1))
                } else {
                    Ok(AuthzDecision::deny(
                        Vec::new(),
                        DenyReason::NoMatchingPermit,
                        1,
                    ))
                }
            })
        }

        fn plan_filter<'a>(
            &'a self,
            _req: &'a FilterRequest,
        ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
            let allowed = self.0;
            Box::pin(async move {
                Ok(if allowed {
                    FilterPlan::AllowAll
                } else {
                    FilterPlan::DenyAll
                })
            })
        }
    }

    #[test]
    fn rotated_authentication_sessions_are_distinct_and_debug_is_redacted() {
        let original = Viewer::authenticated("alice")
            .with_guard("admin")
            .with_auth_session("secret-a");
        let rotated = Viewer::authenticated("alice")
            .with_guard("admin")
            .with_auth_session("secret-b");
        assert_ne!(original, rotated);
        let debug = format!("{original:?}");
        assert!(!debug.contains("secret-a"));
        assert!(debug.contains("[REDACTED]"));
    }

    #[tokio::test]
    async fn viewer_delegates_authorization_and_filter_plan_to_authorizer() {
        let allow_viewer = Viewer::from_principal(PrincipalUid::new("AdminUser", "7").unwrap())
            .with_tenant("acme")
            .with_authorizer(Arc::new(StaticAuthorizer(true)));
        assert!(allow_viewer.can_action("Record::Action::View").await.unwrap());
        assert_eq!(
            allow_viewer
                .plan_filter("Record::Action::List", "Record", Vec::new())
                .await
                .unwrap(),
            FilterPlan::AllowAll
        );

        let unauth = Viewer::anonymous().with_authorizer(Arc::new(StaticAuthorizer(true)));
        assert!(!unauth.can_action("Record::Action::View").await.unwrap());
    }
}
