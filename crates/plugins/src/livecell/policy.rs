//! 页面与 Fly Resource 复用统一 `core::auth::Authorizer`：viewer 换回 kxed 身份后走 `AppCtx::auth()`。

use crate::livecell::app_ctx::PageCallFailure;
use crate::livecell::{LivecellAppCtx, PageCallError};
use kxed_core::auth::{AccessResource, AuthContext, AuthzRequest, PrincipalUid};
use kxed_core::{AppCtx, AppErr, Identity};
use kxed_livecell::Viewer;
use std::sync::Arc;

impl LivecellAppCtx {
    /// 经统一 `core::auth::Authorizer` 判定 viewer 能否对 `resource` 执行 `action`。
    pub async fn authorize<R>(
        &self,
        viewer: &Viewer,
        action: &str,
        resource: &R,
    ) -> Result<(), PageCallError>
    where
        R: AccessResource,
    {
        let (app, who) = self.viewer_identity(viewer).await?;
        let Some(who) = who else {
            return Err(failed(AppErr::unauthorized()));
        };
        let principal =
            resolve_viewer_principal(&app, viewer, &who).map_err(|e| failed(e.into()))?;
        let uid = resource.resource_uid().map_err(|e| failed(e.into()))?;
        let req = AuthzRequest::new(principal, action)
            .with_resource(uid, resource.resource_attrs())
            .with_context(AuthContext::from_identity(&who));
        app.auth()
            .authorize_request(&req)
            .await
            .map(|_| ())
            .map_err(failed)
    }

    /// 决定页面上是否显示某个操作时用：允许返回 `true`，拒绝或匿名返回 `false`。
    pub async fn can<R>(
        &self,
        viewer: &Viewer,
        action: &str,
        resource: &R,
    ) -> Result<bool, PageCallError>
    where
        R: AccessResource,
    {
        let (app, who) = self.viewer_identity(viewer).await?;
        let Some(who) = who else {
            return Ok(false);
        };
        let principal =
            resolve_viewer_principal(&app, viewer, &who).map_err(|e| failed(e.into()))?;
        let uid = resource.resource_uid().map_err(|e| failed(e.into()))?;
        let req = AuthzRequest::new(principal, action)
            .with_resource(uid, resource.resource_attrs())
            .with_context(AuthContext::from_identity(&who));
        let decision = app.auth().inspect_request(&req).await.map_err(failed)?;
        Ok(decision.is_allowed())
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

fn resolve_viewer_principal(
    app: &AppCtx,
    viewer: &Viewer,
    who: &Identity,
) -> Result<PrincipalUid, kxed_core::auth::AuthzError> {
    if let Some(pt) = crate::livecell::viewer_grants::configured_principal_type(
        &app.app_state(),
        Some(who.guard().as_str()),
    ) {
        return PrincipalUid::new(pt, who.subject());
    }
    if let Some(principal) = viewer.principal().filter(|p| p.id() == who.subject()) {
        return Ok(principal);
    }
    PrincipalUid::new(who.guard().as_str(), who.subject())
}

fn failed(error: AppErr) -> PageCallError {
    PageCallError(PageCallFailure::Failed(error))
}
