//! `FlyPage<P>` 用户事件路由、页头动作派发与两步预览确认协调。

use super::PageContract;
use super::runtime::FlyPage;
use crate::fly::parts::{PageActionOutcome, PageActionPhase};
use crate::fly::resource::ResourceErrorKind;
use crate::fly::resource::feedback::notify_error;
use crate::sdui::{ComponentEvent, ComponentOperation, EventCtx, LiveError, LiveResult};

impl<P: PageContract> FlyPage<P> {
    pub(super) async fn dispatch_event(
        &mut self,
        event: ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if let Some(error) = &self.error {
            if error.kind() == ResourceErrorKind::Denied {
                return Err(LiveError::from(error.clone()));
            }
            return Ok(());
        }
        if let Err(error) = self.check_access(ctx.viewer()).await {
            if error.is_retryable() {
                notify_error(ctx, &error);
            } else {
                self.fail_terminal(error.clone());
            }
            return Err(LiveError::from(error));
        }
        if self.actions.apply(&event, ctx) {
            return Ok(());
        }
        let is_call = matches!(event.operation, ComponentOperation::Call { .. });
        if let Some(outcome) = self.dispatch_page_action(&event, ctx).await {
            return outcome;
        }
        let handled_by_workbench = if self.workbench.is_empty() {
            false
        } else {
            match self
                .workbench
                .dispatch_event(&mut self.page, &event, ctx)
                .await
            {
                Ok(handled) => handled,
                Err(error) => return self.handle_runtime_error(error, ctx),
            }
        };
        if !handled_by_workbench && let Err(error) = self.page.event(event, ctx).await {
            return self.handle_runtime_error(error, ctx);
        }
        if is_call && !self.actions.is_empty() {
            let runner = ctx.procedures().ok().map(|p| p.runner());
            if let Err(error) = self.refresh_actions(ctx.viewer(), runner).await {
                return self.handle_runtime_error(error, ctx);
            }
        }
        Ok(())
    }

    pub(super) async fn dispatch_page_action(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> Option<LiveResult> {
        let pending = self.actions.match_call(event)?;
        if pending.phase() == PageActionPhase::PreviewBack {
            self.actions.cancel_preview(&pending, ctx);
            return Some(Ok(()));
        }
        let runner = ctx.procedures().ok().map(|p| p.runner());
        if pending.bound_procedure().is_some()
            && let Err(error) = self.refresh_actions(ctx.viewer(), runner).await
        {
            return Some(self.handle_runtime_error(error, ctx));
        }
        let allowed = if pending.bound_procedure().is_some() || pending.has_backend() {
            true
        } else {
            match self
                .page
                .authorize_action(ctx.viewer(), pending.name())
                .await
            {
                Ok(allowed) => allowed,
                Err(error) => return Some(self.handle_runtime_error(error, ctx)),
            }
        };
        let validated = if pending.phase() == PageActionPhase::Execute && pending.has_preview() {
            match self.actions.take_preview(&pending, allowed, ctx) {
                Ok(validated) => validated,
                Err(PageActionOutcome::Denied) => {
                    let runner = ctx.procedures().ok().map(|p| p.runner());
                    let _ = self.refresh_actions(ctx.viewer(), runner).await;
                    return Some(Ok(()));
                }
                Err(_) => return Some(Ok(())),
            }
        } else {
            match self.actions.validate_call(pending.clone(), allowed, ctx) {
                Ok(validated) => validated,
                Err(PageActionOutcome::Denied) => {
                    let runner = ctx.procedures().ok().map(|p| p.runner());
                    let _ = self.refresh_actions(ctx.viewer(), runner).await;
                    return Some(Ok(()));
                }
                Err(_) => return Some(Ok(())),
            }
        };
        if validated.has_backend() {
            match self
                .actions
                .authorize_backend_submission(&validated, ctx.viewer())
                .await
            {
                Ok(true) => {}
                Ok(false) => {
                    notify_error(
                        ctx,
                        &crate::fly::ResourceError::builtin(
                            crate::fly::ResourceErrorKind::Denied,
                            "fly-action-denied",
                        ),
                    );
                    let runner = ctx.procedures().ok().map(|p| p.runner());
                    let _ = self.refresh_actions(ctx.viewer(), runner).await;
                    return Some(Ok(()));
                }
                Err(error) => return Some(self.handle_runtime_error(error, ctx)),
            }
        }
        if pending.phase() == PageActionPhase::Preview {
            let preview_result = if validated.has_backend() {
                self.actions.preview_backend(&validated, ctx.viewer()).await
            } else {
                self.page
                    .preview_action(ctx.viewer(), validated.name(), validated.data())
                    .await
            };
            match preview_result {
                Ok(preview) => {
                    let preview = preview.unwrap_or_else(|| {
                        crate::fly::resource::actions::each_preview::fallback_page_preview(ctx)
                    });
                    self.actions.store_preview(validated, &preview, ctx);
                    return Some(Ok(()));
                }
                Err(error) => {
                    self.actions.finish_call(validated, Err(error), ctx);
                    return Some(Ok(()));
                }
            }
        }
        let result = if validated.bound_procedure().is_some() {
            self.actions.execute_procedure(&validated, ctx).await
        } else if validated.has_backend() {
            self.actions.execute_backend(&validated, ctx.viewer()).await
        } else {
            self.page
                .run_action(validated.name(), validated.data(), ctx)
                .await
        };
        let outcome = self.actions.finish_call(validated, result, ctx);
        if let PageActionOutcome::Succeeded { action } = outcome {
            if !self.workbench.is_empty() {
                let triggers = [
                    super::PageTrigger::ActionSucceeded(action),
                    super::PageTrigger::AnyActionSucceeded,
                ];
                if let Err(error) = self
                    .workbench
                    .run_refresh(&mut self.page, &triggers, false, ctx)
                    .await
                {
                    return Some(self.handle_runtime_error(error, ctx));
                }
            }
            let runner = ctx.procedures().ok().map(|p| p.runner());
            if let Err(error) = self.refresh_actions(ctx.viewer(), runner).await {
                return Some(self.handle_runtime_error(error, ctx));
            }
        }
        Some(Ok(()))
    }
}
