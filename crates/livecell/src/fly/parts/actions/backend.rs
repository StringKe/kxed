//! `PageActions` 的自包含 `OperationAction` 后端执行方法（授权、预览、执行）。

use super::PageActions;
use super::dispatch::{PageActionOutcome, PageActionPhase, PendingPageAction, ValidatedPageAction};
use crate::fly::resource::OperationPreview;
use crate::fly::resource::actions::{RawActionTarget, RawOperationRequest};
use crate::fly::resource::feedback::notify_error;
use crate::fly::{ResourceAction, ResourceError};
use crate::sdui::{ComponentEvent, EventCtx, Viewer};
use serde_json::Value;
use std::future::Future;

impl PageActions {
    /// 实时复核自包含 `OperationAction` 权限。
    pub async fn authorize_backend(
        &self,
        pending: &PendingPageAction,
        viewer: &Viewer,
    ) -> Result<bool, ResourceError> {
        let Some(backend) = self
            .actions
            .iter()
            .find(|a| a.name() == pending.name())
            .and_then(ResourceAction::backend)
        else {
            return Ok(false);
        };
        backend.authorize(viewer, &RawActionTarget::Page).await
    }

    /// 实时复核自包含 `OperationAction` 提交期权限（携带已校验的真实表单数据与确认令牌）。
    pub async fn authorize_backend_submission(
        &self,
        validated: &ValidatedPageAction,
        viewer: &Viewer,
    ) -> Result<bool, ResourceError> {
        let Some(backend) = self
            .actions
            .iter()
            .find(|a| a.name() == validated.name())
            .and_then(ResourceAction::backend)
        else {
            return Ok(false);
        };
        let req = RawOperationRequest {
            viewer: viewer.clone(),
            target: RawActionTarget::Page,
            data: validated.data().clone(),
            idempotency_key: None,
            confirm_token: validated.confirm_token().map(str::to_owned),
        };
        backend.authorize_submission(&req).await
    }

    /// 执行自包含 `OperationAction` 的预览回调。
    pub async fn preview_backend(
        &self,
        validated: &ValidatedPageAction,
        viewer: &Viewer,
    ) -> Result<Option<OperationPreview>, ResourceError> {
        let Some(backend) = self
            .actions
            .iter()
            .find(|a| a.name() == validated.name())
            .and_then(ResourceAction::backend)
        else {
            return Ok(None);
        };
        let req = RawOperationRequest {
            viewer: viewer.clone(),
            target: RawActionTarget::Page,
            data: validated.data().clone(),
            idempotency_key: None,
            confirm_token: None,
        };
        backend.preview(&req).await
    }

    /// 执行自包含 `OperationAction` 的处理与审计回调。
    pub async fn execute_backend(
        &self,
        validated: &ValidatedPageAction,
        viewer: &Viewer,
    ) -> Result<(), ResourceError> {
        let Some(backend) = self
            .actions
            .iter()
            .find(|a| a.name() == validated.name())
            .and_then(ResourceAction::backend)
        else {
            return Err(ResourceError::failed("page action has no bound operation"));
        };
        let req = RawOperationRequest {
            viewer: viewer.clone(),
            target: RawActionTarget::Page,
            data: validated.data().clone(),
            idempotency_key: None,
            confirm_token: validated.confirm_token().map(str::to_owned),
        };
        backend.execute(&req).await
    }

    /// 一步分派便捷入口：串接匹配、实时复核鉴权、Modal 校验、两步预览、执行（`OperationAction` / `procedure` / 宿主回调）与反馈。
    pub async fn dispatch<Auth, AuthFut, Run, RunFut>(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
        authorize: Auth,
        run: Run,
    ) -> Option<PageActionOutcome>
    where
        Auth: Fn(&str) -> AuthFut,
        AuthFut: Future<Output = Result<bool, ResourceError>>,
        Run: FnOnce(&str, &Value) -> RunFut,
        RunFut: Future<Output = Result<(), ResourceError>>,
    {
        let pending = self.match_call(event)?;
        if pending.phase() == PageActionPhase::PreviewBack {
            return Some(self.cancel_preview(&pending, ctx));
        }
        let allowed = if pending.bound_procedure().is_some() {
            self.allowed.contains(pending.name())
        } else if pending.has_backend() {
            true
        } else {
            match authorize(pending.name()).await {
                Ok(allowed) => allowed,
                Err(error) => {
                    notify_error(ctx, &error);
                    return Some(PageActionOutcome::Failed);
                }
            }
        };
        let validated = if pending.phase() == PageActionPhase::Execute && pending.has_preview() {
            match self.take_preview(&pending, allowed, ctx) {
                Ok(validated) => validated,
                Err(outcome) => return Some(outcome),
            }
        } else {
            match self.validate_call(pending.clone(), allowed, ctx) {
                Ok(validated) => validated,
                Err(outcome) => return Some(outcome),
            }
        };
        if validated.has_backend() {
            match self
                .authorize_backend_submission(&validated, ctx.viewer())
                .await
            {
                Ok(true) => {}
                Ok(false) => {
                    notify_error(
                        ctx,
                        &ResourceError::builtin(
                            crate::fly::ResourceErrorKind::Denied,
                            "fly-action-denied",
                        ),
                    );
                    return Some(PageActionOutcome::Denied);
                }
                Err(error) => {
                    notify_error(ctx, &error);
                    return Some(PageActionOutcome::Failed);
                }
            }
        }
        if pending.phase() == PageActionPhase::Preview && validated.has_backend() {
            match self.preview_backend(&validated, ctx.viewer()).await {
                Ok(Some(preview)) => return Some(self.store_preview(validated, &preview, ctx)),
                Ok(None) => {}
                Err(error) => return Some(self.finish_call(validated, Err(error), ctx)),
            }
        }
        let result = if validated.bound_procedure().is_some() {
            self.execute_procedure(&validated, ctx).await
        } else if validated.has_backend() {
            self.execute_backend(&validated, ctx.viewer()).await
        } else {
            run(validated.name(), validated.data()).await
        };
        Some(self.finish_call(validated, result, ctx))
    }
}
