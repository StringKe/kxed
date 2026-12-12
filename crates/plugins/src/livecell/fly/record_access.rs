use crate::livecell::fly::into_resource_error;
use crate::livecell::LivecellAppCtx;
use kxed_core::auth::{AccessResource, AuthContext, AuthzRequest, PrincipalUid};
use kxed_livecell::fly::{ResourceAccess, ResourceError, ResourceOperation};
use kxed_livecell::Viewer;

impl LivecellAppCtx {
    /// 一条记录在 Fly 里开放的查看、编辑与删除，经统一 `core::auth::Authorizer`
    /// 按 `view_action` / `update_action` / `delete_action` 判定。
    pub async fn record_access<R>(
        &self,
        viewer: &Viewer,
        record: &R,
        view_action: &str,
        update_action: &str,
        delete_action: &str,
    ) -> Result<ResourceAccess, ResourceError>
    where
        R: AccessResource,
    {
        let (app, who) = self.viewer_identity(viewer).await?;
        let Some(who) = who else {
            return Ok(ResourceAccess::none());
        };
        let principal =
            if let Some(pt) = crate::livecell::viewer_grants::configured_principal_type(
                &app.app_state(),
                Some(who.guard().as_str()),
            ) {
                PrincipalUid::new(pt, who.subject())
            } else if let Some(principal) = viewer.principal().filter(|p| p.id() == who.subject()) {
                Ok(principal)
            } else {
                PrincipalUid::new(who.guard().as_str(), who.subject())
            }
            .map_err(|err| into_resource_error(kxed_core::AppErr::from(err)))?;
        let resource_uid = record
            .resource_uid()
            .map_err(|err| into_resource_error(kxed_core::AppErr::from(err)))?;
        let attrs = record.resource_attrs();
        let auth_ctx = AuthContext::from_identity(&who);

        let view_req = AuthzRequest::new(principal.clone(), view_action)
            .with_resource(resource_uid.clone(), attrs.clone())
            .with_context(auth_ctx.clone());
        let update_req = AuthzRequest::new(principal.clone(), update_action)
            .with_resource(resource_uid.clone(), attrs.clone())
            .with_context(auth_ctx.clone());
        let delete_req = AuthzRequest::new(principal, delete_action)
            .with_resource(resource_uid, attrs)
            .with_context(auth_ctx);

        let auth = app.auth();
        let (view_decision, update_decision, delete_decision) = tokio::try_join!(
            async {
                auth.inspect_request(&view_req)
                    .await
                    .map_err(into_resource_error)
            },
            async {
                auth.inspect_request(&update_req)
                    .await
                    .map_err(into_resource_error)
            },
            async {
                auth.inspect_request(&delete_req)
                    .await
                    .map_err(into_resource_error)
            },
        )?;

        let mut access = ResourceAccess::none();
        if view_decision.is_allowed() {
            access = access.allow(ResourceOperation::View);
        }
        if update_decision.is_allowed() {
            access = access.allow(ResourceOperation::Update);
        }
        if delete_decision.is_allowed() {
            access = access.allow(ResourceOperation::Delete);
        }
        Ok(access)
    }
}
