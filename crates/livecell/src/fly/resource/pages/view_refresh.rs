//! 详情页自动刷新、动态 `schema_state` 合并以及与内嵌子表的 `info`/`streams`/`on_stream` 协调。

use super::{ViewPage, runner_of};
use crate::fly::refresh::{RefreshDriver, RefreshPolicy, RefreshTick, is_user_interacting};
use crate::fly::resource::{ResourceContract, view_content::merge_schema_state};
use crate::runtime::TopicMessage;
use crate::sdui::{EventCtx, LiveResult, MountCtx, StreamItem, StreamSpec};
use serde_json::Value;
use std::sync::Arc;

const VIEW_REFRESH_PREFIX: &str = "$view-refresh";

pub(super) type SchemaStateFn = Arc<dyn Fn(&Value) -> Value + Send + Sync>;

impl<R: ResourceContract> ViewPage<R> {
    /// 覆盖详情页自动刷新策略（默认在 mount 时取 `ResourceContract::view_refresh(&id)`）。
    pub fn refresh_policy(mut self, policy: RefreshPolicy) -> Self {
        self.refresh = RefreshDriver::new(Some(policy));
        self.explicit_refresh = true;
        self
    }

    /// 按当前已加载记录向 `schema_state()` 贡献自定义字段，与激活子表的 `schema_state()` 自动合并。
    pub fn schema_state_with(
        mut self,
        f: impl Fn(&Value) -> Value + Send + Sync + 'static,
    ) -> Self {
        self.schema_state_fn = Some(Arc::new(f));
        self
    }

    pub(super) fn mount_refresh(&mut self, id: &R::Id, ctx: &mut MountCtx<'_>) {
        if !self.explicit_refresh {
            self.refresh = RefreshDriver::new(self.resource.view_refresh(id));
        }
        self.refresh.mount(ctx);
    }

    pub(super) fn note_mutation_reloaded(&mut self) {
        self.refresh.reset_polls();
        let _ = self.refresh.take_deferred(false);
    }

    pub(super) fn is_busy(&self, ctx: &EventCtx<'_>) -> bool {
        is_user_interacting(ctx, false, !self.actions.previews.is_empty())
    }

    pub(super) fn view_schema_state(&self) -> Value {
        if self.error.is_some() {
            return Value::Null;
        }
        let child = if self.view_content.is_active() {
            self.view_content.schema_state()
        } else {
            self.relations.schema_state()
        };
        let own = self
            .schema_state_fn
            .as_ref()
            .map_or(Value::Null, |f| f(&self.record));
        merge_schema_state(child, own)
    }

    pub(super) fn view_streams(&self) -> Vec<StreamSpec> {
        if self.error.is_some() {
            return Vec::new();
        }
        let poll_active = self
            .refresh
            .policy()
            .filter(|policy| policy.poll_interval().is_some())
            .is_some_and(|policy| policy.should_poll_record(&self.record));
        let mut specs = self.refresh.streams(VIEW_REFRESH_PREFIX, poll_active);
        if self.view_content.is_active() {
            specs.extend(self.view_content.streams());
        } else {
            specs.extend(self.relations.streams());
        }
        specs
    }

    pub(super) async fn view_info(
        &mut self,
        message: &TopicMessage,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if self.error.is_some() {
            ctx.skip_render();
            return Ok(());
        }
        ctx.render_page();
        if !self
            .refresh
            .on_topic(&message.topic, ctx, VIEW_REFRESH_PREFIX)
        {
            ctx.skip_render();
        }
        let mut any_render = ctx.will_render_page();

        ctx.render_page();
        if self.view_content.is_active() {
            self.view_content.info(message, ctx).await?;
        } else {
            self.relations.info(message, ctx).await?;
        }
        any_render |= ctx.will_render_page();

        if any_render {
            ctx.render_page();
        } else {
            ctx.skip_render();
        }
        Ok(())
    }

    pub(super) async fn view_on_stream(
        &mut self,
        item: StreamItem,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if self.error.is_some() {
            ctx.skip_render();
            return Ok(());
        }
        if item.key().starts_with("rel:") {
            let handled = if self.view_content.is_active() {
                self.view_content.on_stream(item, ctx).await?
            } else {
                self.relations.on_stream(item, ctx).await?
            };
            if !handled {
                ctx.skip_render();
            }
            return Ok(());
        }
        let busy = self.is_busy(ctx);
        match self.refresh.on_stream(VIEW_REFRESH_PREFIX, &item, busy) {
            RefreshTick::Reload => self.silent_reload(ctx).await,
            RefreshTick::Deferred | RefreshTick::Ignored => {
                ctx.skip_render();
                Ok(())
            }
        }
    }

    pub(crate) async fn silent_reload(&mut self, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.error.is_some() || self.is_busy(ctx) {
            ctx.skip_render();
            return Ok(());
        }
        let Some(id) = self.id.clone() else {
            ctx.skip_render();
            return Ok(());
        };
        match self
            .load(ctx.viewer(), runner_of(ctx.procedures()), id.clone())
            .await
        {
            Ok(()) => {
                if self.view_content.is_active() {
                    let updated = self.resource.view_content(&self.record);
                    self.view_content.update_content(updated);
                    self.view_content
                        .refresh_all_badges(&id, ctx.viewer())
                        .await;
                } else {
                    self.relations.refresh_all_badges(&id, ctx.viewer()).await;
                }
                ctx.render_page();
            }
            Err(error) if error.is_retryable() => {
                tracing::warn!(
                    target: "kxed::livecell",
                    resource = %R::label(),
                    %error,
                    "view silent_reload kept existing record after retryable error"
                );
                ctx.skip_render();
            }
            Err(error) => {
                self.fail(error);
                ctx.render_page();
            }
        }
        Ok(())
    }

    pub(super) async fn flush_deferred_refresh(&mut self, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.error.is_some() {
            return Ok(());
        }
        let busy = self.is_busy(ctx);
        if self.refresh.take_deferred(busy) {
            self.silent_reload(ctx).await?;
        }
        Ok(())
    }
}
