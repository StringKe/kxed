//! 页面与 Fly Resource 复用应用经 `App::policy` 登记的 Policy：viewer 换回 kxed 身份后走 `AppCtx::authorize_as`，与 HTTP handler 的 `ctx.authorize` 共用同一条规则。

use crate::livecell::app_ctx::PageCallFailure;
use crate::livecell::{LivecellAppCtx, PageCallError};
use kxed_core::{AppCtx, AppErr, Identity};
use kxed_livecell::Viewer;
use std::sync::Arc;

impl LivecellAppCtx {
    /// 按 `R` 登记的 Policy 判定 viewer 能否对 `resource` 做 `action`。
    /// `?` 在页面 `event` 里得到 `LiveError`、在 Fly service 里得到 `ResourceError`：拒绝与匿名 viewer 是 Denied，`Decision::NotFound` 是 NotFound，判定依赖故障可重试，未登记 Policy 是内部错误。
    pub async fn authorize<R>(
        &self,
        viewer: &Viewer,
        action: &str,
        resource: &R,
    ) -> Result<(), PageCallError>
    where
        R: Send + Sync + 'static,
    {
        let (app, who) = self.viewer_identity(viewer).await?;
        let Some(who) = who else {
            return Err(failed(AppErr::unauthorized()));
        };
        app.authorize_as(&who, action, resource)
            .await
            .map_err(failed)
    }

    /// 决定页面上是否显示某个操作时用：`Allow` 为 true，拒绝、`NotFound` 与匿名 viewer 为 false；依赖故障与未登记仍是错误。
    pub async fn can<R>(
        &self,
        viewer: &Viewer,
        action: &str,
        resource: &R,
    ) -> Result<bool, PageCallError>
    where
        R: Send + Sync + 'static,
    {
        let (app, who) = self.viewer_identity(viewer).await?;
        let Some(who) = who else {
            return Ok(false);
        };
        app.can_as(&who, action, resource).await.map_err(failed)
    }

    /// 匿名或凭据已失效的 viewer 身份为 `None`；授权拒绝是预期结果，不像 [`LivecellAppCtx::call`] 那样记 warn。
    pub(crate) async fn viewer_identity(
        &self,
        viewer: &Viewer,
    ) -> Result<(AppCtx, Option<Arc<Identity>>), PageCallError> {
        let app = self
            .require()
            .map_err(|error| PageCallError(PageCallFailure::NotStarted(error)))?;
        let who = crate::livecell::viewer_identity::resolve(&app.app_state(), viewer, None)
            .await
            .map_err(failed)?;
        Ok((app, who))
    }
}

fn failed(error: AppErr) -> PageCallError {
    PageCallError(PageCallFailure::Failed(error))
}
