//! 一个 Resource 的导出与导入入口：每次请求先过 Panel 准入与租户核对，再按列表级 `access` 与 `authorize_action`
//! 判定，与页头按钮的可见性同一组条件；按钮只是入口，直接打这两条地址得到同样的结论。

use super::document::{self, Exit};
use super::export::{self, CsvDownload};
use super::format::{TransferDownload, TransferFormats};
use super::import;
use super::receipt;
use super::{Head, Transfer, TransferFailure, TransferRequest};
use crate::fly::panel::{FrameVisit, PanelDefaults, PanelFrame, PanelFramer};
use crate::fly::resource::access::authorize;
use crate::fly::resource::actions::transfer::{EXPORT, IMPORT};
use crate::fly::resource::{
    ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation, ResourceRoutes,
};
use crate::sdui::{ComponentFuture, Viewer};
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
    /// 挂在 Panel 里时导入页带 Panel 外壳，准入改由它与侧栏导航一并裁决。
    framer: Option<PanelFramer>,
    /// 所属 Panel 的全局默认值，确保导出路由与列表页使用同一份默认排序与分页策略。
    defaults: PanelDefaults,
}

/// 准入通过后的 Resource、绑定后的地址与导入页外壳（不在 Panel 里或导出时没有）。
type Entered<R> = (Arc<R>, ResourceRoutes, Option<PanelFrame>);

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
            framer: None,
            defaults: PanelDefaults::new(),
        }
    }

    pub(crate) fn with_frame(mut self, framer: PanelFramer) -> Self {
        self.framer = Some(framer);
        self
    }

    pub(crate) fn with_defaults(mut self, defaults: PanelDefaults) -> Self {
        self.defaults = defaults;
        self
    }

    /// Panel 准入，`Ok(None)` 是拒绝。导入页有外壳时与侧栏导航同一次裁决并带回外壳，其余只问 gate。
    async fn admit(
        &self,
        request: &TransferRequest,
        routes: &ResourceRoutes,
        framed: bool,
    ) -> Result<Option<Option<PanelFrame>>, String> {
        let list = routes.index();
        match self.framer.as_ref().filter(|_| framed) {
            Some(framer) => {
                let visit = FrameVisit {
                    viewer: request.viewer.clone(),
                    active_path: Some(list),
                    params: request.params.clone(),
                    language: request.language.clone(),
                    return_to: routes.import(),
                };
                Ok(framer(visit).await?.map(Some))
            }
            None => {
                let gate = (self.gate)(request.viewer.clone(), list, request.params.clone());
                Ok(gate.await?.then_some(None))
            }
        }
    }

    /// 绑定地址、过 Panel 准入，再要求列表级 `operation` 与内置动作 `action` 都放行；被拒时留痕，导出与导入地址可以绕过列表页直接请求。
    async fn enter(
        &self,
        request: &TransferRequest,
        operation: ResourceOperation,
        action: &str,
        framed: bool,
    ) -> Result<Entered<R>, Box<Refused>> {
        let entered = self.checked(request, operation, action, framed).await;
        if let Err(refused) = &entered {
            crate::fly::resource::denied::report::<R>(&refused.0, action, []).await;
        }
        entered
    }

    async fn checked(
        &self,
        request: &TransferRequest,
        operation: ResourceOperation,
        action: &str,
        framed: bool,
    ) -> Result<Entered<R>, Box<Refused>> {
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
        let frame = match self.admit(request, &routes, framed).await {
            Ok(Some(frame)) => frame,
            Ok(None) => return Err(Box::new((denied(), back))),
            Err(_) => {
                let error = ResourceError::operation(ResourceErrorKind::Failed);
                return Err(Box::new((error, back)));
            }
        };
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
            Ok(()) => Ok((resource, routes, frame)),
            Err(error) => Err(Box::new((error, back))),
        }
    }

    fn failure(request: &TransferRequest, head: &Head, (error, back): Refused) -> TransferFailure {
        let exit = back.map(|list| Exit::to_list(&request.language, list));
        document::failure(&request.language, &error, exit, None, head)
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
        head: Head,
        formats: TransferFormats,
    ) -> ComponentFuture<'_, Result<CsvDownload, TransferFailure>> {
        Box::pin(async move {
            let (resource, routes, _) = self
                .enter(&request, ResourceOperation::List, EXPORT, false)
                .await
                .map_err(|error| Self::failure(&request, &head, *error))?;
            let back = routes.index();
            crate::fly::panel::defaults::scope_async(
                self.defaults.clone(),
                export::run(resource, routes, &request, &formats),
            )
            .await
            .map_err(|error| Self::failure(&request, &head, (error, Some(back))))
        })
    }

    fn export_formatted(
        &self,
        request: TransferRequest,
        head: Head,
        formats: TransferFormats,
    ) -> ComponentFuture<'_, Result<TransferDownload, TransferFailure>> {
        Box::pin(async move {
            let (resource, routes, _) = self
                .enter(&request, ResourceOperation::List, EXPORT, false)
                .await
                .map_err(|error| Self::failure(&request, &head, *error))?;
            let back = routes.index();
            crate::fly::panel::defaults::scope_async(
                self.defaults.clone(),
                export::run_formatted(resource, routes, &request, &formats),
            )
            .await
            .map_err(|error| Self::failure(&request, &head, (error, Some(back))))
        })
    }

    fn import_page(
        &self,
        request: TransferRequest,
        head: Head,
        formats: TransferFormats,
    ) -> ComponentFuture<'_, Result<String, TransferFailure>> {
        Box::pin(async move {
            let (resource, routes, frame) = self
                .enter(&request, ResourceOperation::Create, IMPORT, true)
                .await
                .map_err(|error| Self::failure(&request, &head, *error))?;
            let frame = frame.map(|frame| frame.with_head(head.tags.clone()));
            Ok(import::form(
                resource.as_ref(),
                &import::Page {
                    routes: &routes,
                    request: &request,
                    frame: frame.as_ref(),
                    head: &head,
                    formats: &formats,
                },
            ))
        })
    }

    fn import(
        &self,
        request: TransferRequest,
        head: Head,
        formats: TransferFormats,
        filename: Option<String>,
        bytes: Vec<u8>,
    ) -> ComponentFuture<'_, Result<String, TransferFailure>> {
        Box::pin(async move {
            let (resource, routes, frame) = self
                .enter(&request, ResourceOperation::Create, IMPORT, true)
                .await
                .map_err(|error| Self::failure(&request, &head, *error))?;
            let frame = frame.map(|frame| frame.with_head(head.tags.clone()));
            let page = import::Page {
                routes: &routes,
                request: &request,
                frame: frame.as_ref(),
                head: &head,
                formats: &formats,
            };
            import::run(resource.as_ref(), &page, filename.as_deref(), &bytes).await
        })
    }

    fn import_too_large(
        &self,
        request: TransferRequest,
        head: Head,
        formats: TransferFormats,
    ) -> ComponentFuture<'_, TransferFailure> {
        Box::pin(async move {
            match self
                .enter(&request, ResourceOperation::Create, IMPORT, true)
                .await
            {
                Ok((_, routes, frame)) => import::too_large(&import::Page {
                    routes: &routes,
                    request: &request,
                    frame: frame
                        .map(|frame| frame.with_head(head.tags.clone()))
                        .as_ref(),
                    head: &head,
                    formats: &formats,
                }),
                Err(error) => Self::failure(&request, &head, *error),
            }
        })
    }

    fn import_template(
        &self,
        request: TransferRequest,
        head: Head,
        formats: TransferFormats,
    ) -> ComponentFuture<'_, Result<TransferDownload, TransferFailure>> {
        Box::pin(async move {
            let (resource, routes, _) = self
                .enter(&request, ResourceOperation::Create, IMPORT, false)
                .await
                .map_err(|error| Self::failure(&request, &head, *error))?;
            let back = routes.index();
            receipt::template(resource.as_ref(), &routes, &request, &formats)
                .map_err(|error| Self::failure(&request, &head, (error, Some(back))))
        })
    }

    fn import_error_receipt(
        &self,
        request: TransferRequest,
        head: Head,
        formats: TransferFormats,
        format_id: String,
        payload: String,
    ) -> ComponentFuture<'_, Result<TransferDownload, TransferFailure>> {
        Box::pin(async move {
            let (_, routes, _) = self
                .enter(&request, ResourceOperation::Create, IMPORT, false)
                .await
                .map_err(|error| Self::failure(&request, &head, *error))?;
            let back = routes.index();
            receipt::error_receipt(&routes, &format_id, &payload, &formats)
                .map_err(|error| Self::failure(&request, &head, (error, Some(back))))
        })
    }
}
