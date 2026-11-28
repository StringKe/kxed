use crate::livecell::fly::into_resource_error;
use crate::livecell::LivecellAppCtx;
use kxed_core::access::Decision;
use kxed_livecell::fly::{ResourceAccess, ResourceError, ResourceErrorKind, ResourceOperation};
use kxed_livecell::Viewer;

impl LivecellAppCtx {
    /// 一条记录在 Fly 里开放的查看、编辑与删除，按 `R` 登记的 Policy 的 `view`、`update`、`delete` 三个动作判定，供 `ResourceContract::access` 在 `id` 为 `Some` 时直接返回；`view` 为 `NotFound` 时返回 NotFound。列表与新建没有记录，仍由 `access` 自己给出。
    pub async fn record_access<R>(
        &self,
        viewer: &Viewer,
        record: &R,
    ) -> Result<ResourceAccess, ResourceError>
    where
        R: Send + Sync + 'static,
    {
        let (app, who) = self.viewer_identity(viewer).await?;
        let Some(who) = who else {
            return Ok(ResourceAccess::none());
        };
        let mut access = match app
            .inspect_as(&who, "view", record)
            .await
            .map_err(into_resource_error)?
        {
            Decision::Allow => ResourceAccess::none().allow(ResourceOperation::View),
            Decision::Deny => ResourceAccess::none(),
            Decision::NotFound => {
                return Err(ResourceError::operation(ResourceErrorKind::NotFound))
            }
            Decision::Unavailable => {
                return Err(ResourceError::operation(ResourceErrorKind::Failed))
            }
        };
        for (action, operation) in [
            ("update", ResourceOperation::Update),
            ("delete", ResourceOperation::Delete),
        ] {
            if app
                .can_as(&who, action, record)
                .await
                .map_err(into_resource_error)?
            {
                access = access.allow(operation);
            }
        }
        Ok(access)
    }
}
