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
        let principal = PrincipalUid::new(who.guard().as_str(), who.subject())
            .map_err(|err| into_resource_error(kxed_core::AppErr::from(err)))?;
        let resource_uid = record
            .resource_uid()
            .map_err(|err| into_resource_error(kxed_core::AppErr::from(err)))?;
        let attrs = record.resource_attrs();
        let auth_ctx = AuthContext::from_identity(&who);

        let mut access = ResourceAccess::none();
        for (action, operation) in [
            (view_action, ResourceOperation::View),
            (update_action, ResourceOperation::Update),
            (delete_action, ResourceOperation::Delete),
        ] {
            let req = AuthzRequest::new(principal.clone(), action)
                .with_resource(resource_uid.clone(), attrs.clone())
                .with_context(auth_ctx.clone());
            let decision = app
                .auth()
                .inspect_request(&req)
                .await
                .map_err(into_resource_error)?;
            if decision.is_allowed() {
                access = access.allow(operation);
            }
        }
        Ok(access)
    }
}
