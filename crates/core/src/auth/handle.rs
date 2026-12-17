use super::{
    AccessResource, ActionSet, AuthContext, Authorizer, AuthzDecision, AuthzError, AuthzRequest,
    BatchAuthzRequest, FilterPlan, FilterRequest, PrincipalUid, SystemCall,
};
use crate::{AppCtx, AppErr};
use std::sync::Arc;

/// 挂载在 [`AppCtx::auth`] 上的统一授权入口句柄。
#[derive(Clone, Copy)]
pub struct AuthHandle<'a> {
    ctx: &'a AppCtx,
}

impl<'a> AuthHandle<'a> {
    pub(crate) fn new(ctx: &'a AppCtx) -> Self {
        Self { ctx }
    }

    /// 取得当前生效的 [`Authorizer`]（优先请求上下文覆写，否则读 `AppState`）。
    pub fn authorizer(&self) -> Result<Arc<dyn Authorizer>, AuthzError> {
        if let Some(request) = self.ctx.request_context() {
            if let Some(authorizer) = request.authorizer() {
                return Ok(authorizer);
            }
        }
        self.ctx
            .state::<Arc<dyn Authorizer>>()
            .map(|installed| Arc::clone(&*installed))
            .ok_or(AuthzError::AuthorizerNotRegistered)
    }

    /// 取得当前请求的 [`PrincipalUid`]。
    pub fn principal(&self) -> Option<PrincipalUid> {
        self.ctx.request_context()?.principal()
    }

    /// 取得当前请求的 [`AuthContext`]（自动补全 `client_ip` 与 `request_id`）。
    pub fn auth_context(&self) -> AuthContext {
        let mut auth_ctx = self
            .ctx
            .request_context()
            .map_or_else(AuthContext::default, |request| request.auth_context());
        if auth_ctx.client_ip.is_none() {
            auth_ctx.client_ip = self.ctx.client_ip();
        }
        if auth_ctx.tenant.is_none() {
            if let Some(tenant) = self.ctx.explicit_tenant() {
                auth_ctx.tenant = Some(tenant.as_str().to_owned());
            }
        }
        auth_ctx
    }

    /// 单条资源判定并直接拦截（拒绝返回 403，未认证返回 401，引擎缺失返回 500）。
    pub async fn authorize<A, R>(&self, action: A, resource: &R) -> Result<AuthzDecision, AppErr>
    where
        A: ActionSet,
        R: AccessResource,
    {
        let (principal, auth_ctx) = self.require_principal_and_context().await?;
        let request = AuthzRequest::for_resource(principal, action, resource, auth_ctx)?;
        let authorizer = self.authorizer()?;
        Ok(authorizer.authorize(&request).await?)
    }

    /// 单条资源判定并返回结构化 [`AuthzDecision`]（拒绝不抛错，供 UI/诊断展示）。
    pub async fn inspect<A, R>(&self, action: A, resource: &R) -> Result<AuthzDecision, AppErr>
    where
        A: ActionSet,
        R: AccessResource,
    {
        let (principal, auth_ctx) = self.require_principal_and_context().await?;
        let request = AuthzRequest::for_resource(principal, action, resource, auth_ctx)?;
        let authorizer = self.authorizer()?;
        Ok(authorizer.inspect(&request).await?.enforce_fail_closed())
    }

    /// 仅按动作执行粗粒度授权判定（无具体资源实例，适用于路由层或 Create 类动作）。
    pub async fn authorize_action<A: ActionSet>(&self, action: A) -> Result<AuthzDecision, AppErr> {
        let (principal, auth_ctx) = self.require_principal_and_context().await?;
        let request = AuthzRequest::for_action(principal, action).with_context(auth_ctx);
        let authorizer = self.authorizer()?;
        Ok(authorizer.authorize(&request).await?)
    }

    /// 针对列表/查询生成三态 [`FilterPlan`]。
    pub async fn plan_filter<R, A>(&self, action: A) -> Result<FilterPlan, AppErr>
    where
        R: AccessResource,
        A: ActionSet,
    {
        let (principal, auth_ctx) = self.require_principal_and_context().await?;
        let request = FilterRequest::for_resource::<A, R>(principal, action, auth_ctx);
        let authorizer = self.authorizer()?;
        Ok(authorizer.plan_filter(&request).await?)
    }

    /// 批量过滤内存资源目录，返回当前主体有权执行 `action` 的子集（保持原序）。
    pub async fn filter_resources<R, A>(
        &self,
        action: A,
        resources: impl IntoIterator<Item = R>,
    ) -> Result<Vec<R>, AppErr>
    where
        R: AccessResource,
        A: ActionSet,
    {
        let items: Vec<R> = resources.into_iter().collect();
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let (principal, auth_ctx) = self.require_principal_and_context().await?;
        let request = BatchAuthzRequest::for_resources(principal, action, &items, auth_ctx)?;
        let authorizer = self.authorizer()?;
        let allowed = authorizer.authorize_batch(&request).await?;
        Ok(items
            .into_iter()
            .zip(allowed)
            .filter_map(|(item, ok)| ok.then_some(item))
            .collect())
    }

    /// 批量过滤内存资源切片，返回当前主体有权执行 `action` 的引用子集（保持原序）。
    pub async fn filter_resource_refs<'b, R, A>(
        &self,
        action: A,
        resources: &'b [R],
    ) -> Result<Vec<&'b R>, AppErr>
    where
        R: AccessResource,
        A: ActionSet,
    {
        if resources.is_empty() {
            return Ok(Vec::new());
        }
        let (principal, auth_ctx) = self.require_principal_and_context().await?;
        let request = BatchAuthzRequest::for_resources(principal, action, resources, auth_ctx)?;
        let authorizer = self.authorizer()?;
        let allowed = authorizer.authorize_batch(&request).await?;
        Ok(resources
            .iter()
            .zip(allowed)
            .filter_map(|(item, ok)| ok.then_some(item))
            .collect())
    }

    /// 代指定主体与上下文执行单条资源判定（Task / Resident / 异步队列场景）。
    pub async fn authorize_as<A, R>(
        &self,
        principal: PrincipalUid,
        context: AuthContext,
        action: A,
        resource: &R,
    ) -> Result<AuthzDecision, AppErr>
    where
        A: ActionSet,
        R: AccessResource,
    {
        let request = AuthzRequest::for_resource(principal, action, resource, context)?;
        let authorizer = self.authorizer()?;
        Ok(authorizer.authorize(&request).await?)
    }

    /// 代指定主体与上下文执行诊断判定。
    pub async fn inspect_as<A, R>(
        &self,
        principal: PrincipalUid,
        context: AuthContext,
        action: A,
        resource: &R,
    ) -> Result<AuthzDecision, AppErr>
    where
        A: ActionSet,
        R: AccessResource,
    {
        let request = AuthzRequest::for_resource(principal, action, resource, context)?;
        let authorizer = self.authorizer()?;
        Ok(authorizer.inspect(&request).await?.enforce_fail_closed())
    }

    /// 使用具名系统逃生口 [`SystemCall`] 执行资源判定（映射到 `System::<name>`）。
    pub async fn authorize_system<A, R>(
        &self,
        system_call: &SystemCall,
        action: A,
        resource: &R,
    ) -> Result<AuthzDecision, AppErr>
    where
        A: ActionSet,
        R: AccessResource,
    {
        let context = self
            .auth_context()
            .with_system_call_reason(system_call.reason().to_owned());
        self.authorize_as(system_call.principal_uid(), context, action, resource)
            .await
    }

    /// 直接按原始 [`AuthzRequest`] 调用引擎判定。
    pub async fn authorize_request(&self, request: &AuthzRequest) -> Result<AuthzDecision, AppErr> {
        let authorizer = self.authorizer()?;
        Ok(authorizer.authorize(request).await?)
    }

    /// 直接按原始 [`AuthzRequest`] 调用引擎诊断。
    pub async fn inspect_request(&self, request: &AuthzRequest) -> Result<AuthzDecision, AppErr> {
        let authorizer = self.authorizer()?;
        Ok(authorizer.inspect(request).await?.enforce_fail_closed())
    }

    /// 直接按原始 [`FilterRequest`] 调用引擎生成过滤计划。
    pub async fn plan_filter_request(&self, request: &FilterRequest) -> Result<FilterPlan, AppErr> {
        let authorizer = self.authorizer()?;
        Ok(authorizer.plan_filter(request).await?)
    }

    /// 直接按原始 [`BatchAuthzRequest`] 调用引擎批量判定内存资源目录。
    pub async fn authorize_batch(&self, request: &BatchAuthzRequest) -> Result<Vec<bool>, AppErr> {
        let authorizer = self.authorizer()?;
        Ok(authorizer.authorize_batch(request).await?)
    }

    async fn require_principal_and_context(&self) -> Result<(PrincipalUid, AuthContext), AppErr> {
        if self.ctx.is_identity_unavailable() {
            return Err(AppErr::authentication_unavailable());
        }
        // 长连接上若存在 Identity，则先复用连接级认证复查，确保撤销/登出立即生效。
        if self.ctx.identity().is_some() {
            let _ = self.ctx.require_identity().await?;
        }
        let principal = self.principal().ok_or_else(AppErr::unauthorized)?;
        Ok((principal, self.auth_context()))
    }
}
