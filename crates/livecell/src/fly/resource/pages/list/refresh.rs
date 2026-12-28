//! 列表页自动刷新：接入 `RefreshPolicy` / `RefreshDriver`，提供不清空勾选与筛选的静默重载及弹窗期延后补刷。

use super::{ListPage, runner_of};
use crate::fly::refresh::{RefreshDriver, RefreshPolicy, RefreshTick, is_user_interacting};
use crate::fly::resource::ResourceContract;
use crate::runtime::TopicMessage;
use crate::sdui::{EventCtx, LiveResult, StreamItem, StreamSpec};
use serde_json::Value;

const LIST_REFRESH_PREFIX: &str = "$list-refresh";

impl<R: ResourceContract> ListPage<R> {
    /// 覆盖列表页自动刷新策略（默认取 `ResourceContract::list_refresh`）。
    pub fn refresh_policy(mut self, policy: RefreshPolicy) -> Self {
        self.refresh = RefreshDriver::new(Some(policy));
        self
    }

    pub(super) fn note_mutation_reloaded(&mut self) {
        self.refresh.reset_polls();
        let _ = self.refresh.take_deferred(false);
    }

    pub(super) fn is_busy(&self, ctx: &EventCtx<'_>) -> bool {
        is_user_interacting(
            ctx,
            self.table.has_drafts(),
            !self.actions.previews.is_empty(),
        )
    }

    /// 静默刷新当前列表：保留分页、筛选、排序与已勾选行，不弹 Toast，嵌入式列表不误触 `ctx.navigate`。
    pub(crate) async fn silent_reload(&mut self, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.error.is_some() || self.is_busy(ctx) {
            ctx.skip_render();
            return Ok(());
        }
        match self.authorize_list(ctx.viewer()).await {
            Ok(true) => {}
            Ok(false) => {
                ctx.render_page();
                return Ok(());
            }
            Err(error) => {
                tracing::warn!(
                    target: "kxed::livecell",
                    resource = %R::label(),
                    %error,
                    "list silent_reload skipped due to retryable authorize_list error"
                );
                ctx.skip_render();
                return Ok(());
            }
        }
        if let Err(error) = self.init_tabs(ctx.viewer()).await {
            tracing::warn!(
                target: "kxed::livecell",
                resource = %R::label(),
                %error,
                "list silent_reload kept existing filter tabs after init_tabs failure"
            );
        }
        self.table.load().await;
        if !self.table.matches_location() && self.embedded_namespace.is_none() {
            self.table.sync_url_in_place(ctx);
        }
        self.refresh_header_widgets(ctx.viewer()).await;
        match self
            .authorize_rows(ctx.viewer(), runner_of(ctx.procedures()))
            .await
        {
            Ok(()) => {}
            Err(error) if error.is_retryable() => {
                tracing::warn!(
                    target: "kxed::livecell",
                    resource = %R::label(),
                    %error,
                    "list silent_reload kept existing row grants after retryable authorize_rows error"
                );
            }
            Err(error) => self.reject(error),
        }
        ctx.render_page();
        Ok(())
    }

    pub(super) fn list_info(
        &mut self,
        message: &TopicMessage,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if self.error.is_some() {
            ctx.skip_render();
            return Ok(());
        }
        let prefix = match &self.embedded_namespace {
            Some(slug) => format!("rel:{slug}:{LIST_REFRESH_PREFIX}"),
            None => LIST_REFRESH_PREFIX.to_owned(),
        };
        if !self.refresh.on_topic(&message.topic, ctx, &prefix) {
            ctx.skip_render();
        }
        Ok(())
    }

    pub(super) fn list_streams(&self) -> Vec<StreamSpec> {
        if self.error.is_some() {
            return Vec::new();
        }
        let poll_active = self
            .refresh
            .policy()
            .filter(|policy| policy.poll_interval().is_some())
            .is_some_and(|policy| {
                let rows: Vec<Value> = self
                    .table
                    .loaded_records()
                    .iter()
                    .map(|row| row.value().clone())
                    .collect();
                policy.should_poll_rows(&rows)
            });
        self.refresh.streams(LIST_REFRESH_PREFIX, poll_active)
    }

    pub(super) async fn list_on_stream(
        &mut self,
        item: StreamItem,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if self.error.is_some() {
            ctx.skip_render();
            return Ok(());
        }
        let busy = self.is_busy(ctx);
        match self.refresh.on_stream(LIST_REFRESH_PREFIX, &item, busy) {
            RefreshTick::Reload => self.silent_reload(ctx).await,
            RefreshTick::Deferred | RefreshTick::Ignored => {
                ctx.skip_render();
                Ok(())
            }
        }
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
