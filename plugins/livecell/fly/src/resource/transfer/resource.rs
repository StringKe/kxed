//! 一个 Resource 的导出与导入入口：每次请求先过 Panel 准入与租户核对，再按列表级 `access` 与 `authorize_action`
//! 判定，与页头按钮的可见性同一组条件；按钮只是入口，直接打这两条地址得到同样的结论。

use super::document::{self, Exit};
use super::export::{self, CsvDownload};
use super::import;
use super::{Transfer, TransferFailure, TransferRequest};
use crate::resource::access::authorize;
use crate::resource::actions::transfer::{EXPORT, IMPORT};
use crate::resource::{
    ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation, ResourceRoutes,
};
use kxed_livecell_sdui::{ComponentFuture, Viewer};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Panel 的准入：参数是 viewer、绑定后的列表地址与路由参数，`Ok(false)` 是拒绝，`Err` 是暂时不可用。
pub(crate) type PanelGate = Arc<
    dyn Fn(
            Viewer,
            String,
            BTreeMap<String, String>,
        ) -> ComponentFuture<'static, Result<bool, String>>
        + Send
        + Sync,
>;

pub(crate) struct ResourceTransfer<R> {
    factory: Arc<dyn Fn() -> R + Send + Sync>,
    routes: ResourceRoutes,
    gate: PanelGate,
}

impl<R: ResourceContract> ResourceTransfer<R> {
    pub(crate) fn new(
        factory: Arc<dyn Fn() -> R + Send + Sync>,
        routes: ResourceRoutes,
        gate: PanelGate,
    ) -> Self {
        Self {
            factory,
            routes,
            gate,
        }
    }

    /// 绑定地址、过 Panel 准入，再要求列表级 `operation` 与内置动作 `action` 都放行。
    async fn enter(
        &self,
        request: &TransferRequest,
        operation: ResourceOperation,
        action: &str,
    ) -> Result<(Arc<R>, ResourceRoutes), Box<Refused>> {
        let routes = self
            .routes
            .bind_with(|name| request.params.get(name).map(String::as_str))
            .ok_or_else(|| {
                Box::new((
                    ResourceError::builtin(ResourceErrorKind::NotFound, "fly-record-not-found"),
                    None,
                ))
            })?;
        let back = Some(routes.index());
        let gate = (self.gate)(
            request.viewer.clone(),
            routes.index(),
            request.params.clone(),
        );
        match gate.await {
            Ok(true) => {}
            Ok(false) => return Err(Box::new((denied(), back))),
            Err(_) => {
                let error = ResourceError::operation(ResourceErrorKind::Failed);
                return Err(Box::new((error, back)));
            }
        }
        let resource = Arc::new((self.factory)());
        let viewer = &request.viewer;
        let checked = async {
            authorize(resource.as_ref(), viewer, None, ResourceOperation::List)
                .await?
                .require(operation)?;
            match resource.authorize_action(viewer, action, None).await? {
                true => Ok(()),
                false => Err(ResourceError::builtin(
                    ResourceErrorKind::Denied,
                    "fly-action-denied",
                )),
            }
        };
        match checked.await {
            Ok(()) => Ok((resource, routes)),
            Err(error) => Err(Box::new((error, back))),
        }
    }

    fn failure(request: &TransferRequest, (error, back): Refused) -> TransferFailure {
        let exit = back.map(|list| Exit::to_list(&request.language, list));
        document::failure(&request.language, &error, exit)
    }
}

/// 被拒的原因与结果页回到的列表地址；没有绑定出列表地址时没有出口。
type Refused = (ResourceError, Option<String>);

fn denied() -> ResourceError {
    ResourceError::builtin(ResourceErrorKind::Denied, "fly-operation-denied")
}

impl<R: ResourceContract> Transfer for ResourceTransfer<R> {
    fn export(
        &self,
        request: TransferRequest,
    ) -> ComponentFuture<'_, Result<CsvDownload, TransferFailure>> {
        Box::pin(async move {
            let (resource, routes) = self
                .enter(&request, ResourceOperation::List, EXPORT)
                .await
                .map_err(|error| Self::failure(&request, *error))?;
            let back = routes.index();
            export::run(resource, routes, &request)
                .await
                .map_err(|error| Self::failure(&request, (error, Some(back))))
        })
    }

    fn import_page(
        &self,
        request: TransferRequest,
    ) -> ComponentFuture<'_, Result<String, TransferFailure>> {
        Box::pin(async move {
            let (_, routes) = self
                .enter(&request, ResourceOperation::Create, IMPORT)
                .await
                .map_err(|error| Self::failure(&request, *error))?;
            Ok(import::page::<R>(&routes, &request))
        })
    }

    fn import(
        &self,
        request: TransferRequest,
        bytes: Vec<u8>,
    ) -> ComponentFuture<'_, Result<String, TransferFailure>> {
        Box::pin(async move {
            let (resource, routes) = self
                .enter(&request, ResourceOperation::Create, IMPORT)
                .await
                .map_err(|error| Self::failure(&request, *error))?;
            import::run(resource.as_ref(), &routes, &request, &bytes).await
        })
    }

    fn import_too_large(&self, request: TransferRequest) -> ComponentFuture<'_, TransferFailure> {
        Box::pin(async move {
            match self
                .enter(&request, ResourceOperation::Create, IMPORT)
                .await
            {
                Ok((_, routes)) => import::too_large(&routes, &request),
                Err(error) => Self::failure(&request, *error),
            }
        })
    }
}
