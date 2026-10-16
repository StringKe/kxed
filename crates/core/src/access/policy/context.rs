use super::registry::{PolicyRegistry, Resolved};
use super::Decision;
use crate::{AppCtx, AppErr, Identity};
use std::future::Future;

impl AppCtx {
    /// 按 `R` 登记的 Policy 判定当前身份能否对 `resource` 做 `action`：放行 `Ok(())`，`Deny` 403，`NotFound` 404，`Unavailable` 503；
    /// 没有身份 401（Task 与 Resident 没有请求身份，改用 [`AppCtx::authorize_as`]），认证存储不可用 503，长连接上撤销之后 401；
    /// `R` 没有登记 Policy 时 500 `policy_not_registered`。
    #[track_caller]
    pub fn authorize<'a, R>(
        &'a self,
        action: &'a str,
        resource: &'a R,
    ) -> impl Future<Output = Result<(), AppErr>> + Send + 'a
    where
        R: Send + Sync + 'static,
    {
        let inspected = self.inspect(action, resource);
        async move { inspected.await?.into_result() }
    }

    /// 决定界面上是否显示某个操作时用：`Allow` 为 true，`Deny`、`NotFound` 与没有身份为 false；
    /// 依赖故障与未登记 Policy 仍返回错误，不当成拒绝吞掉。
    #[track_caller]
    pub fn can<'a, R>(
        &'a self,
        action: &'a str,
        resource: &'a R,
    ) -> impl Future<Output = Result<bool, AppErr>> + Send + 'a
    where
        R: Send + Sync + 'static,
    {
        let resolved = Resolved::<R>::find(self.state::<PolicyRegistry>());
        async move {
            let resolved = resolved?;
            if self.identity().is_none() && !self.is_identity_unavailable() {
                return Ok(false);
            }
            allowed(self.decide(&resolved, action, resource).await?)
        }
    }

    /// 返回结论本身，由调用方自己决定响应；身份与未登记的错误同 [`AppCtx::authorize`]。
    #[track_caller]
    pub fn inspect<'a, R>(
        &'a self,
        action: &'a str,
        resource: &'a R,
    ) -> impl Future<Output = Result<Decision, AppErr>> + Send + 'a
    where
        R: Send + Sync + 'static,
    {
        let resolved = Resolved::<R>::find(self.state::<PolicyRegistry>());
        async move { self.decide(&resolved?, action, resource).await }
    }

    /// 代 `who` 判定，对应 Laravel 的 `Gate::forUser`：Task、Resident 用发起方放进 payload 的身份，Livecell 页面用 viewer 的身份。
    /// 角色与权限向 `who` 所属 guard 的 `GuardAccess` 读取，与请求里的 `ctx.grants()` 同一来源；身份是否仍有效由调用方保证，
    /// 这里不查登出与撤销。结论到响应的映射与未登记的错误同 [`AppCtx::authorize`]。
    #[track_caller]
    pub fn authorize_as<'a, R>(
        &'a self,
        who: &'a Identity,
        action: &'a str,
        resource: &'a R,
    ) -> impl Future<Output = Result<(), AppErr>> + Send + 'a
    where
        R: Send + Sync + 'static,
    {
        let inspected = self.inspect_as(who, action, resource);
        async move { inspected.await?.into_result() }
    }

    /// 代 `who` 判定的 [`AppCtx::can`]。
    #[track_caller]
    pub fn can_as<'a, R>(
        &'a self,
        who: &'a Identity,
        action: &'a str,
        resource: &'a R,
    ) -> impl Future<Output = Result<bool, AppErr>> + Send + 'a
    where
        R: Send + Sync + 'static,
    {
        let inspected = self.inspect_as(who, action, resource);
        async move { allowed(inspected.await?) }
    }

    /// 代 `who` 判定的 [`AppCtx::inspect`]。
    #[track_caller]
    pub fn inspect_as<'a, R>(
        &'a self,
        who: &'a Identity,
        action: &'a str,
        resource: &'a R,
    ) -> impl Future<Output = Result<Decision, AppErr>> + Send + 'a
    where
        R: Send + Sync + 'static,
    {
        let resolved = Resolved::<R>::find(self.state::<PolicyRegistry>());
        async move {
            let resolved = resolved?;
            let grants = self.read_grants(who).await?;
            Ok(resolved.decide(who, &grants, action, resource).await)
        }
    }

    /// `grants()` 已按认证记录复查身份，之后取到的身份就是这次复查通过的那一个。
    async fn decide<R>(
        &self,
        resolved: &Resolved<R>,
        action: &str,
        resource: &R,
    ) -> Result<Decision, AppErr>
    where
        R: Send + Sync + 'static,
    {
        let grants = self.grants().await?;
        let who = self.identity().ok_or_else(AppErr::unauthorized)?;
        Ok(resolved.decide(&who, &grants, action, resource).await)
    }
}

fn allowed(decision: Decision) -> Result<bool, AppErr> {
    match decision {
        Decision::Allow => Ok(true),
        Decision::Deny | Decision::NotFound => Ok(false),
        Decision::Unavailable => Err(AppErr::authorization_unavailable()),
    }
}
