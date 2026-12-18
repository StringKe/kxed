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
    session: Option<ViewerSession>,
    impersonator: Option<Arc<str>>,
    /// 连接元信息，不参与比对：同一页面换了网络仍属于同一访问者。匿名调用按它限流。
    client_ip: Option<IpAddr>,
    /// 当前请求的无端口主机名与协议，不参与比对；用于多 Host 场景下展开侧栏应用链接中的 `{host}` / `{scheme}`。
    request_host: Option<Arc<str>>,
    request_scheme: Option<Arc<str>>,
    /// 构造本 `Viewer` 的请求编号，不参与比对；错误结果页据此给出可在日志里追查的编号。
    request_id: Option<Arc<str>>,
    /// 当前命令与后续页面共享的一次性结果编号。只在命令产生待展示结果时赋值，不参与身份比对。
    #[cfg(feature = "fly")]
    result: Option<Arc<std::sync::OnceLock<Arc<str>>>>,
    /// 当前会话的表单 CSRF 令牌（不参与比对、不进 Debug），供顶栏一键退出等原生 POST 表单使用。
    csrf_token: Option<Arc<str>>,
    /// 强类型主体标识（显式注入优先，缺省由 `(guard, subject)` 派生）。
    principal: Option<PrincipalUid>,
    /// 请求安全上下文（不参与页面身份比对）。
    auth_context: Option<Arc<AuthContext>>,
    /// 进程内唯一 `Authorizer` 句柄（不参与页面身份比对）。
    authorizer: Option<Arc<dyn Authorizer>>,
    /// 会话自带的当前租户成员角色（不参与页面身份比对）。
    roles: Option<Arc<[String]>>,
    /// 授权引擎 / `EntityStore` 展开的应用岗位与角色标识（如 `gw_gamestore:site_admin`，不参与页面身份比对）。
    app_roles: Option<Arc<[String]>>,
    /// 授权引擎 / `EntityStore` 展开的所属用户组标识（不参与页面身份比对）。
    groups: Option<Arc<[String]>>,
}

impl PartialEq for Viewer {
    fn eq(&self, other: &Self) -> bool {
        let key = |viewer: &Self| {
            (
                viewer.guard.clone(),
                viewer.subject.clone(),
                viewer.tenant.clone(),
                viewer.session.clone(),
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
        let mut ctx = self.auth_context.as_deref().cloned().unwrap_or_default();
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

    /// 记录构造本 `Viewer` 的请求编号（不参与身份比对）。首屏是 HTTP 请求的编号，HTTP 命令是该命令请求的编号，WebSocket 是握手请求的编号。
    pub fn with_request_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.request_id = Some(id.into());
        self
    }

    pub fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref()
    }

    /// 命令请求的 `Viewer` 不带首屏时注入的来源与 CSRF 令牌；事件重渲染从挂载时的 `Viewer` 补齐，页面外壳才不会丢启动器与退出表单。
    pub(crate) fn with_page_meta_from(mut self, page: &Self) -> Self {
        self.request_host = self.request_host.or_else(|| page.request_host.clone());
        self.request_scheme = self.request_scheme.or_else(|| page.request_scheme.clone());
        self.csrf_token = self.csrf_token.or_else(|| page.csrf_token.clone());
        #[cfg(feature = "fly")]
        {
            self.result = Some(Arc::default());
        }
        self
    }

    pub fn with_csrf_token(mut self, token: impl Into<Arc<str>>) -> Self {
        self.csrf_token = Some(token.into());
        self
    }

    pub fn csrf_token(&self) -> Option<&str> {
        self.csrf_token.as_deref()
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

    pub fn with_roles(mut self, roles: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.roles = Some(roles.into_iter().map(Into::into).collect());
        self
    }

    /// 会话凭据自带的当前租户成员角色：Fly 无状态 SSO 子站给出 Cookie 里总台签发的角色（可能为空列表），不含授权同步下发的应用岗位。
    /// `None` 表示会话不携带角色（如有状态会话），应用要按 `subject` 与 `tenant` 自行查询，不能当作没有角色。
    pub fn roles(&self) -> Option<&[String]> {
        self.roles.as_deref()
    }

    /// 注入由授权引擎或 `EntityStore` 解析出的应用岗位/角色列表（不参与页面身份比对）。
    pub fn with_app_roles(mut self, roles: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.app_roles = Some(roles.into_iter().map(Into::into).collect());
        self
    }

    /// 授权同步 / `EntityStore` 解析出的当前主体应用岗位与角色标识（如 `"gw_gamestore:site_admin"`）；
    /// `None` 表示当前入口未挂载授权实体存储或尚未解析，`Some(&[])` 表示已解析但未分配岗位。
    pub fn app_roles(&self) -> Option<&[String]> {
        self.app_roles.as_deref()
    }

    /// 注入由授权引擎或 `EntityStore` 解析出的所属用户组列表（不参与页面身份比对）。
    pub fn with_groups(mut self, groups: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.groups = Some(groups.into_iter().map(Into::into).collect());
        self
    }

    /// 授权同步 / `EntityStore` 解析出的当前主体所属用户组标识列表。
    pub fn groups(&self) -> Option<&[String]> {
        self.groups.as_deref()
    }
}

mod authz;
mod debug;
mod profile;
#[cfg(feature = "fly")]
mod result;
mod session;
#[cfg(test)]
mod tests;

pub use profile::{ViewerProfile, ViewerTenant};
pub(crate) use session::ViewerSession;
