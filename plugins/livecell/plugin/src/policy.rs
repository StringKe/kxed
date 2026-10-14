//! 页面与 Fly Resource 复用应用经 `App::policy` 登记的 Policy：viewer 换回 kxed 身份后走 `AppCtx::authorize_as`，
//! 与 HTTP handler 的 `ctx.authorize` 是同一条规则，不在页面里再写一遍。

use crate::app_ctx::PageCallFailure;
use crate::{LivecellAppCtx, PageCallError};
use kxed_core::{AppCtx, AppErr, GuardName, Identity};
use kxed_livecell::Viewer;

impl LivecellAppCtx {
    /// 按 `R` 登记的 Policy 判定 viewer 能否对 `resource` 做 `action`。`?` 在页面 `event` 里得到 `LiveError`、在 Fly service 里得到
    /// `ResourceError`：拒绝与匿名 viewer 是 Denied，`Decision::NotFound` 是 NotFound，判定依赖故障可重试，未登记 Policy 是内部错误。
    pub async fn authorize<R>(
        &self,
        viewer: &Viewer,
        action: &str,
        resource: &R,
    ) -> Result<(), PageCallError>
    where
        R: Send + Sync + 'static,
    {
        let (app, who) = self.viewer_identity(viewer)?;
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
        let (app, who) = self.viewer_identity(viewer)?;
        let Some(who) = who else {
            return Ok(false);
        };
        app.can_as(&who, action, resource).await.map_err(failed)
    }

    /// 匿名 viewer 的身份为 `None`；授权拒绝是预期结果，不像 [`LivecellAppCtx::call`] 那样记 warn。
    pub(crate) fn viewer_identity(
        &self,
        viewer: &Viewer,
    ) -> Result<(AppCtx, Option<Identity>), PageCallError> {
        let app = self
            .require()
            .map_err(|error| PageCallError(PageCallFailure::NotStarted(error)))?;
        Ok((app, identity_of(viewer)))
    }
}

fn failed(error: AppErr) -> PageCallError {
    PageCallError(PageCallFailure::Failed(error))
}

/// 没有 guard 或 subject 的 viewer 是匿名的。
fn identity_of(viewer: &Viewer) -> Option<Identity> {
    identity_for(
        GuardName::new(viewer.guard()?).ok()?,
        viewer.subject()?,
        viewer,
    )
}

/// scheme 不参与裁决，用固定标记补齐；带上认证记录 ID，受限 token 的 abilities 上限因此同样生效。
pub(crate) fn identity_for(guard: GuardName, subject: &str, viewer: &Viewer) -> Option<Identity> {
    let mut identity = Identity::new(guard, subject, "livecell").ok()?;
    if let Some(tenant) = viewer.tenant() {
        identity = identity.with_tenant(tenant).ok()?;
    }
    if let Some(session) = viewer.auth_session() {
        identity = identity.with_auth_session(session).ok()?;
    }
    Some(identity)
}
