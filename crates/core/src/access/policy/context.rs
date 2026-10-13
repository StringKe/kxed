use super::registry::{PolicyRegistry, Resolved};
use super::Decision;
use crate::{AppCtx, AppErr};
use std::future::Future;

impl AppCtx {
    /// 按 `R` 登记的 Policy 判定当前身份能否对 `resource` 做 `action`：放行 `Ok(())`，`Deny` 403，`NotFound` 404，`Unavailable` 503；
    /// 没有身份 401，认证存储不可用 503，长连接上撤销之后 401；`R` 没有登记 Policy 时 500 `policy_missing`。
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
            if self.identity().is_none() && !self.identity_unavailable() {
                return Ok(false);
            }
            match self.decide(&resolved, action, resource).await? {
                Decision::Allow => Ok(true),
                Decision::Deny | Decision::NotFound => Ok(false),
                Decision::Unavailable => Err(AppErr::authorization_unavailable()),
            }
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
