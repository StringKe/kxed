//! `FlyPage<P>` 外部事件（topic / 定时流）透传与只读后台自动刷新编排。

use super::PageContract;
use super::runtime::FlyPage;
use crate::fly::refresh::{RefreshTick, is_user_interacting};
use crate::fly::resource::{ResourceError, ResourceErrorKind};
use crate::sdui::{
    EventCtx, LiveError, LiveResult, MountCtx, MountReason, StreamItem, StreamSpec, TopicMessage,
};

const REFRESH_PREFIX: &str = "$fly-page-refresh";

impl<P: PageContract> FlyPage<P> {
    pub(super) fn collect_streams(&self) -> Vec<StreamSpec> {
        if self.error.is_some() {
            return Vec::new();
        }
        let mut specs = self.refresh.streams(REFRESH_PREFIX, true);
        specs.extend(self.page.streams());
        specs
    }

    pub(super) async fn dispatch_info(
        &mut self,
        message: &TopicMessage,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if !self.guard_inbound_access(ctx).await? {
            return Ok(());
        }
        if self.refresh.on_topic(&message.topic, ctx, REFRESH_PREFIX) {
            return Ok(());
        }
        if let Err(error) = self.page.info(message, ctx).await {
            return self.handle_runtime_error(error, ctx);
        }
        Ok(())
    }

    pub(super) async fn dispatch_stream(
        &mut self,
        item: StreamItem,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if !self.guard_inbound_access(ctx).await? {
            return Ok(());
        }
        let busy = is_user_interacting(ctx, false, false);
        match self.refresh.on_stream(REFRESH_PREFIX, &item, busy) {
            RefreshTick::Reload => {
                if let Err(error) = self.workbench.refresh_readonly(&mut self.page, ctx).await {
                    return self.handle_background_error(error, ctx);
                }
                Ok(())
            }
            RefreshTick::Deferred => {
                ctx.skip_render();
                Ok(())
            }
            RefreshTick::Ignored => {
                if let Err(error) = self.page.on_stream(item, ctx).await {
                    return self.handle_runtime_error(error, ctx);
                }
                Ok(())
            }
        }
    }

    /// 补上忙时延后的只读刷新。用户事件本身已经成功，暂时故障只记日志、保留现有读数。
    pub(super) async fn flush_deferred_refresh(&mut self, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.error.is_some() {
            return Ok(());
        }
        let busy = is_user_interacting(ctx, false, false);
        if !self.refresh.take_deferred(busy) {
            return Ok(());
        }
        if let Err(error) = self.workbench.refresh_readonly(&mut self.page, ctx).await {
            if error.kind() == ResourceErrorKind::Denied {
                self.fail_terminal(error.clone());
                return Err(LiveError::from(error));
            }
            tracing::warn!(target: "kxed::livecell", %error, "fly page deferred refresh failed");
        }
        Ok(())
    }

    async fn guard_inbound_access(&mut self, ctx: &mut EventCtx<'_>) -> LiveResult<bool> {
        if let Some(error) = &self.error {
            if error.kind() == ResourceErrorKind::Denied {
                return Err(LiveError::from(error.clone()));
            }
            ctx.skip_render();
            return Ok(false);
        }
        if let Err(error) = self.check_access(ctx.viewer()).await {
            if !error.is_retryable() {
                self.fail_terminal(error.clone());
            } else {
                ctx.skip_render();
            }
            return Err(LiveError::from(error));
        }
        Ok(true)
    }

    fn handle_background_error(
        &mut self,
        error: ResourceError,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if error.kind() == ResourceErrorKind::Denied {
            self.fail_terminal(error.clone());
            return Err(LiveError::from(error));
        }
        ctx.skip_render();
        Err(LiveError::from(error))
    }
}

pub(super) fn mount_outcome(ctx: &MountCtx<'_>, error: Option<&ResourceError>) -> LiveResult {
    let retained = matches!(ctx.reason(), MountReason::Remount | MountReason::Navigate);
    match error {
        Some(error) if retained && error.is_retryable() => Err(LiveError::from(error.clone())),
        _ => Ok(()),
    }
}
