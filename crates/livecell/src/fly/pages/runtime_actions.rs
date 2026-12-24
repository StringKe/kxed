//! `FlyPage<P>` 页头动作派发与两步预览确认协调。

use super::runtime::FlyPage;
use super::PageContract;
use crate::fly::parts::{PageActionOutcome, PageActionPhase};
use crate::sdui::{ComponentEvent, EventCtx, LiveResult};

impl<P: PageContract> FlyPage<P> {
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
        if pending.bound_procedure().is_some() {
            if let Err(error) = self.refresh_actions(ctx.viewer(), runner).await {
                return Some(self.handle_runtime_error(error, ctx));
            }
        }
        let allowed = if pending.bound_procedure().is_some() {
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
        if pending.phase() == PageActionPhase::Preview {
            match self
                .page
                .preview_action(ctx.viewer(), validated.name(), validated.data())
                .await
            {
                Ok(Some(preview)) => {
                    self.actions.store_preview(validated, &preview, ctx);
                    return Some(Ok(()));
                }
                Ok(None) => {}
                Err(error) => {
                    self.actions.finish_call(validated, Err(error), ctx);
                    return Some(Ok(()));
                }
            }
        }
        let result = if validated.bound_procedure().is_some() {
            self.actions.execute_procedure(&validated, ctx).await
        } else {
            self.page
                .run_action(validated.name(), validated.data(), ctx)
                .await
        };
        let outcome = self.actions.finish_call(validated, result, ctx);
        if matches!(outcome, PageActionOutcome::Succeeded { .. }) {
            let runner = ctx.procedures().ok().map(|p| p.runner());
            if let Err(error) = self.refresh_actions(ctx.viewer(), runner).await {
                return Some(self.handle_runtime_error(error, ctx));
            }
        }
        Some(Ok(()))
    }
}
